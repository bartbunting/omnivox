//! Private C boundary used by the paired Swift module. A lane is serially
//! owned. The immutable resource loader and cancellation token may be shared
//! with render operations while their owning references remain live.
use super::{control::PlatformVoice, Worker};
use omnivox_audio::{AudioBuffer, AudioFileLoader, CancellationToken, ToneGenerator};
use std::ffi::{c_char, CStr, CString};
use std::{path::Path, ptr, slice, str};

#[no_mangle]
extern "C" fn ov_ios_worker_new() -> *mut Worker {
    Box::into_raw(Box::new(Worker::new()))
}

#[no_mangle]
unsafe extern "C" fn ov_ios_worker_free(worker: *mut Worker) {
    drop(Box::from_raw(worker));
}

#[no_mangle]
unsafe extern "C" fn ov_ios_set_voices(
    worker: &mut Worker,
    rows: *const c_char,
    preferred: *const c_char,
) -> bool {
    let data = CStr::from_ptr(rows).to_bytes();
    if data.len() > 2 * 1024 * 1024 {
        return false;
    }
    let Ok(voices) = serde_json::from_slice::<Vec<PlatformVoice>>(data) else {
        return false;
    };
    let Ok(preferred) = CStr::from_ptr(preferred).to_str() else {
        return false;
    };
    worker.set_voices(voices, preferred);
    true
}

#[no_mangle]
unsafe extern "C" fn ov_ios_record(
    worker: &mut Worker,
    bytes: *const u8,
    length: usize,
) -> *mut c_char {
    if length == 0 || length > super::RECORD_LIMIT || bytes.is_null() {
        return ptr::null_mut();
    }
    let output = str::from_utf8(slice::from_raw_parts(bytes, length))
        .ok()
        .and_then(|s| worker.record(s));
    output
        .and_then(|o| serde_json::to_string(&o).ok())
        .and_then(|s| CString::new(s).ok())
        .map_or(ptr::null_mut(), CString::into_raw)
}

#[no_mangle]
unsafe extern "C" fn ov_ios_string_free(value: *mut c_char) {
    drop(CString::from_raw(value));
}

#[no_mangle]
unsafe extern "C" fn ov_ios_loader_new(root: *const c_char) -> *mut AudioFileLoader {
    CStr::from_ptr(root)
        .to_str()
        .ok()
        .and_then(|s| AudioFileLoader::with_remote_icons(Some(Path::new(s))).ok())
        .map_or(ptr::null_mut(), |l| Box::into_raw(Box::new(l)))
}

#[no_mangle]
unsafe extern "C" fn ov_ios_loader_free(loader: *mut AudioFileLoader) {
    drop(Box::from_raw(loader));
}

#[no_mangle]
extern "C" fn ov_ios_token_new() -> *mut CancellationToken {
    Box::into_raw(Box::default())
}

#[no_mangle]
extern "C" fn ov_ios_cancel(token: &CancellationToken) {
    token.cancel();
}

#[no_mangle]
unsafe extern "C" fn ov_ios_token_free(token: *mut CancellationToken) {
    drop(Box::from_raw(token));
}

#[no_mangle]
extern "C" fn ov_ios_tone(
    hz: f32,
    ms: u32,
    gain: f32,
    token: &CancellationToken,
) -> *mut AudioBuffer {
    if !(hz > 0.0 && hz <= 24000.0 && (1..=60000).contains(&ms) && (0.0..=1.0).contains(&gain)) {
        return ptr::null_mut();
    }
    ToneGenerator::generate_interruptible(hz, ms, gain, &|| token.is_cancelled())
        .ok()
        .map_or(ptr::null_mut(), |pcm| Box::into_raw(Box::new(pcm)))
}

#[no_mangle]
unsafe extern "C" fn ov_ios_sound(
    loader: &AudioFileLoader,
    path: *const c_char,
    gain: f32,
    token: &CancellationToken,
) -> *mut AudioBuffer {
    if token.is_cancelled() || !(0.0..=1.0).contains(&gain) {
        return ptr::null_mut();
    }
    let Ok(path) = CStr::from_ptr(path).to_str() else {
        return ptr::null_mut();
    };
    let Ok(mut pcm) = loader.load(Path::new(path)) else {
        return ptr::null_mut();
    };
    if token.is_cancelled() {
        return ptr::null_mut();
    }
    for sample in &mut pcm.samples {
        *sample *= gain;
    }
    Box::into_raw(Box::new(pcm))
}

#[no_mangle]
extern "C" fn ov_ios_samples(pcm: &AudioBuffer) -> *const f32 {
    pcm.samples.as_ptr()
}
#[no_mangle]
extern "C" fn ov_ios_frames(pcm: &AudioBuffer) -> usize {
    pcm.frame_count()
}
#[no_mangle]
unsafe extern "C" fn ov_ios_pcm_free(pcm: *mut AudioBuffer) {
    drop(Box::from_raw(pcm));
}
