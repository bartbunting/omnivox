//! The synthesis thread alone owns each engine. Stop can borrow the pointer
//! under the active lock only for Clarus's thread-safe, non-blocking cancel.
use super::{failed, stream::Capture};
use omnivox_tts::{SynthesisRequest, TtsError};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;
use std::sync::{Mutex, MutexGuard};

// US English Adult Male 1, natural clarity. See docs/rate-audits.
// The native control is integral and several neighbouring values coincide.
pub(super) fn native_rate(rate: f32) -> i32 {
    omnivox_tts::rate_calibration::interpolate(
        rate,
        &[
            (0.0, 20.0),
            (0.1, 30.0),
            (0.2, 42.0),
            (1.5, 185.0),
            (2.0, 250.0),
        ],
    )
    .round() as i32
}

type Receiver = unsafe extern "C" fn(*mut c_void, *const i16, usize, u64, i32) -> c_int;
unsafe extern "C" {
    fn clarus_version_string() -> *const c_char;
    fn clarus_status_string(status: c_int) -> *const c_char;
    fn clarus_engine_cancel(engine: *mut c_void);
    fn clarus_engine_free(engine: *mut c_void);
    #[cfg(test)]
    fn clarus_language_count() -> usize;
    #[cfg(test)]
    fn ov_clarus_voice(
        tag: *const c_char,
        index: usize,
        id: *mut *const c_char,
        name: *mut *const c_char,
        gender: *mut i32,
    ) -> c_int;
    fn ov_clarus_open(
        tag: *const c_char,
        id: *const c_char,
        out: *mut *mut c_void,
        rate: c_int,
        pitch: f32,
        range: c_int,
        volume: c_int,
        clarity: c_int,
    ) -> c_int;
    fn ov_clarus_render(
        engine: *mut c_void,
        text: *const c_char,
        length: usize,
        offsets: *const usize,
        count: usize,
        receive: Receiver,
        context: *mut c_void,
    ) -> c_int;
}

pub fn version() -> String {
    // The library owns these constant, NUL-terminated strings for process life.
    unsafe { CStr::from_ptr(clarus_version_string()) }
        .to_string_lossy()
        .into_owned()
}

fn check(status: c_int) -> Result<(), TtsError> {
    if status == 0 {
        return Ok(());
    }
    Err(failed(
        unsafe { CStr::from_ptr(clarus_status_string(status)) }.to_string_lossy(),
    ))
}

#[cfg(test)]
pub fn profiles(language: &str) -> Result<Vec<(String, String, bool)>, TtsError> {
    assert_eq!(unsafe { clarus_language_count() }, super::LANGUAGES.len());
    let tag = CString::new(language).map_err(failed)?;
    let mut profiles = vec![];
    for i in 0..super::PRESETS.len() {
        let mut id = ptr::null();
        let mut name = ptr::null();
        let mut gender = 0;
        // The bridge returns pointers to immutable preset metadata on success.
        unsafe {
            if ov_clarus_voice(tag.as_ptr(), i, &mut id, &mut name, &mut gender) == 0
                || id.is_null()
                || name.is_null()
            {
                return Err(failed(format!("missing {language} voice {i}")));
            }
            profiles.push((
                CStr::from_ptr(id).to_str().map_err(failed)?.to_owned(),
                CStr::from_ptr(name).to_str().map_err(failed)?.to_owned(),
                gender == 1,
            ));
        }
    }
    Ok(profiles)
}

struct Handle(*mut c_void);
// Only the synthesis thread creates, renders and drops a Handle. Another
// thread may call cancel while holding the lock, which prevents freeing it.
unsafe impl Send for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { clarus_engine_free(self.0) }
    }
}

#[derive(Default)]
pub struct Runtime(Mutex<Option<Handle>>);

struct Active<'a>(&'a Runtime);
impl Drop for Active<'_> {
    fn drop(&mut self) {
        self.0.slot().take();
    }
}

impl Runtime {
    fn slot(&self) -> MutexGuard<'_, Option<Handle>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn stop(&self) {
        if let Some(engine) = self.slot().as_ref() {
            unsafe { clarus_engine_cancel(engine.0) }
        }
    }
    pub fn busy(&self) -> bool {
        self.slot().is_some()
    }

    pub fn render(
        &self,
        request: &SynthesisRequest,
        language: &str,
        preset: &str,
        clarity: i32,
        stream: &mut Capture<'_>,
    ) -> Result<(), TtsError> {
        let tag = CString::new(language).map_err(failed)?;
        let id = CString::new(preset).map_err(failed)?;
        let settings = &request.settings;
        if !settings.pitch.is_finite() || !settings.volume.is_finite() {
            return Err(TtsError::InvalidParameter(
                "Clarus requires finite pitch and volume".into(),
            ));
        }
        let rate = native_rate(settings.rate);
        let range = request
            .normalized_acss
            .pitch_range
            .map_or(-1, |value| (100.0 * value.clamp(0., 1.)).round() as i32);
        let volume = (settings.volume.clamp(0., 1.) * 100.).round() as i32;
        let mut raw = ptr::null_mut();
        check(unsafe {
            ov_clarus_open(
                tag.as_ptr(),
                id.as_ptr(),
                &mut raw,
                rate,
                settings.pitch.clamp(0.5, 2.),
                range,
                volume,
                clarity,
            )
        })?;
        let handle = Handle(raw);
        {
            let mut active = self.slot();
            if active.is_some() {
                return Err(failed("concurrent synthesis"));
            }
            *active = Some(handle);
        }
        let _active = Active(self);
        stream.check()?;
        let offsets = stream.offsets();
        // All inputs and the exclusively borrowed callback context live until
        // this synchronous call returns. No callback can outlive this scope.
        let status = unsafe {
            ov_clarus_render(
                raw,
                request.text.as_ptr().cast(),
                request.text.len(),
                offsets.as_ptr(),
                offsets.len(),
                receive,
                ptr::from_mut(stream).cast(),
            )
        };
        if let Some(error) = stream.error.take() {
            return Err(error);
        }
        check(status)
    }
}

unsafe extern "C" fn receive(
    context: *mut c_void,
    pcm: *const i16,
    count: usize,
    offset: u64,
    mark: i32,
) -> c_int {
    let capture = unsafe { &mut *context.cast::<Capture<'_>>() };
    if capture.error.is_some() {
        return 1;
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        if mark > 0 {
            return capture.mark(mark as usize, offset);
        }
        if pcm.is_null() || count > omnivox_tts::helper_protocol::MAX_HELPER_SYNTHESIS_BYTES / 2 {
            return Err(failed("invalid native PCM block"));
        }
        // The bridge only exposes the current callback's signed mono buffer.
        capture.audio(unsafe { std::slice::from_raw_parts(pcm, count) }, offset)
    }))
    .unwrap_or_else(|_| Err(failed("panic in audio callback")));
    capture.error = result.err();
    c_int::from(capture.error.is_some())
}
