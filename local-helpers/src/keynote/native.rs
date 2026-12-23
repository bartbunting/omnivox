//! The pinned C89 API calls these functions synchronously, always on the
//! speaking thread. Keep the handle and the borrowed sink on that thread.
use super::{failed, Stream, TtsError};
use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void, CStr};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr::NonNull;

#[link(name = "bst", kind = "static")]
unsafe extern "C" {
    fn bst_create() -> *mut c_void;
    fn bst_destroy(handle: *mut c_void);
    fn bst_speak_marked(
        handle: *mut c_void,
        text: *const c_char,
        audio: unsafe extern "C" fn(*mut c_void, *const u8, c_ulong) -> c_int,
        mark: unsafe extern "C" fn(*mut c_void, c_uint) -> c_int,
        user: *mut c_void,
    ) -> c_int;
}

struct Handle(NonNull<c_void>);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: this is the only owner of a successful bst_create call.
        unsafe { bst_destroy(self.0.as_ptr()) }
    }
}

struct State<'a, 'b> {
    output: &'a mut Stream<'b>,
    frames: usize,
    volume: f32,
    error: Option<TtsError>,
}

// SAFETY: user must be the pointer from speak, live and exclusively borrowed
// for this callback. Never let a Rust unwind cross the C stack.
unsafe fn callback(
    user: *mut c_void,
    f: impl FnOnce(&mut State<'_, '_>) -> Result<(), TtsError>,
) -> c_int {
    let state = unsafe { &mut *user.cast::<State<'_, '_>>() };
    if state.error.is_some() {
        return 1;
    }
    state.error = match catch_unwind(AssertUnwindSafe(|| f(state))) {
        Ok(result) => result.err(),
        Err(_) => Some(failed("Keynote output callback panicked")),
    };
    c_int::from(state.error.is_some())
}

unsafe extern "C" fn audio(user: *mut c_void, pcm: *const u8, bytes: c_ulong) -> c_int {
    // SAFETY: bst_speak_marked lends the current output buffer for this call
    // only. BST_OUTBUF is 8192 bytes and the default is signed 16-bit LE.
    unsafe {
        callback(user, |state| {
            if pcm.is_null() || bytes > 8192 || !bytes.is_multiple_of(2) {
                return Err(failed("invalid Keynote PCM block"));
            }
            let data = std::slice::from_raw_parts(pcm, bytes as usize);
            let mut samples = [0i16; 512];
            for block in data.chunks(samples.len() * 2) {
                for (sample, pair) in samples.iter_mut().zip(block.chunks_exact(2)) {
                    let native = i16::from_le_bytes([pair[0], pair[1]]);
                    *sample = (f32::from(native) * state.volume).round() as i16;
                }
                let frames = block.len() / 2;
                state.output.block(&samples[..frames], Vec::new(), &[])?;
                state.frames += frames;
            }
            Ok(())
        })
    }
}

unsafe extern "C" fn mark(user: *mut c_void, index: c_uint) -> c_int {
    // SAFETY: the same synchronous borrow applies here. The engine flushes
    // all preceding PCM before reporting an index and resumes afterwards.
    unsafe {
        callback(user, |state| {
            state
                .output
                .block(&[], Vec::new(), &[(index, state.frames)])
        })
    }
}

pub(super) fn speak(text: &CStr, volume: f32, output: &mut Stream<'_>) -> Result<(), TtsError> {
    output.check()?;
    // SAFETY: bst_create takes no arguments and returns a new instance or null.
    let handle =
        Handle(NonNull::new(unsafe { bst_create() }).ok_or_else(|| failed("bst_create failed"))?);
    let mut state = State {
        output,
        frames: 0,
        volume,
        error: None,
    };
    // SAFETY: the engine is fresh. Text and state outlive all callbacks,
    // which never overlap. Returning nonzero interrupts synthesis, so stop
    // never has to access a C instance concurrently.
    let result = unsafe {
        bst_speak_marked(
            handle.0.as_ptr(),
            text.as_ptr(),
            audio,
            mark,
            std::ptr::from_mut(&mut state).cast(),
        )
    };
    if let Some(error) = state.error {
        return Err(error);
    }
    if result != 0 {
        return Err(failed(format!("bst_speak_marked returned {result}")));
    }
    state.output.check()
}
