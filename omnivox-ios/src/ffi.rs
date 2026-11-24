//! Private C boundary used by the paired Swift module. A lane is serially
//! owned. The immutable resource loader and cancellation token may be shared
//! with render operations while their owning references remain live.
use super::{
    control::PlatformVoice,
    mix::{MixClock, ToneMark},
    Worker,
};
use omnivox_audio::{AudioBuffer, AudioFileLoader, CancellationToken, ToneGenerator};
use omnivox_tts::health::{EngineAccess, EnginePermit, RuntimeEngineHealth};
use std::ffi::{c_char, CStr, CString};
use std::sync::Arc;
use std::{path::Path, ptr, slice, str};

#[no_mangle]
extern "C" fn ov_ios_worker_new() -> *mut Worker {
    Box::into_raw(Box::new(Worker::new()))
}

#[no_mangle]
unsafe extern "C" fn ov_ios_worker_free(worker: *mut Worker) {
    drop(Box::from_raw(worker));
}

struct SynthesisAttempt {
    health: Arc<RuntimeEngineHealth>,
    permit: EnginePermit,
}

#[no_mangle]
extern "C" fn ov_ios_synthesis_begin(
    worker: &Worker,
    recovery: &mut bool,
) -> *mut SynthesisAttempt {
    *recovery = false;
    // The admitted item owns its voice and policy. Only runtime health can
    // deny that synthesis attempt after a later inventory or policy update.
    let EngineAccess::Permit(permit) = worker.health.acquire(super::ENGINE) else {
        return ptr::null_mut();
    };
    *recovery = permit == EnginePermit::RecoveryProbe;
    Box::into_raw(Box::new(SynthesisAttempt {
        health: worker.health.clone(),
        permit,
    }))
}

#[no_mangle]
unsafe extern "C" fn ov_ios_synthesis_finish(attempt: *mut SynthesisAttempt, outcome: i32) {
    let attempt = Box::from_raw(attempt);
    match outcome {
        1 => attempt.health.record_success(super::ENGINE, attempt.permit),
        2 => {
            attempt
                .health
                .record_failure(super::ENGINE, "iOS speech synthesis failed");
        }
        _ if attempt.permit == EnginePermit::RecoveryProbe => {
            attempt.health.release_probe(super::ENGINE)
        }
        _ => {}
    }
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
unsafe extern "C" fn ov_ios_local_speech(
    worker: &Worker,
    bytes: *const u8,
    length: usize,
) -> *mut c_char {
    if bytes.is_null() || length == 0 || length > super::RECORD_LIMIT {
        return ptr::null_mut();
    }
    let Ok(words) = str::from_utf8(slice::from_raw_parts(bytes, length)) else {
        return ptr::null_mut();
    };
    let item = worker.speech(words.to_owned(), &worker.logical_settings(None, None), None);
    owned_string(serde_json::to_string(&item).ok())
}

#[no_mangle]
unsafe extern "C" fn ov_ios_timing_sample(
    worker: &Worker,
    bytes: *const u8,
    length: usize,
) -> *mut c_char {
    if bytes.is_null()
        || length == 0
        || length > omnivox_tts::timeline_protocol::MAX_TIMELINE_ENCODED_BYTES
    {
        return ptr::null_mut();
    }
    str::from_utf8(slice::from_raw_parts(bytes, length))
        .ok()
        .and_then(|payload| worker.timing_sample(payload))
        .and_then(|items| serde_json::to_string(&items).ok())
        .and_then(|json| CString::new(json).ok())
        .map_or(ptr::null_mut(), CString::into_raw)
}

#[no_mangle]
unsafe extern "C" fn ov_ios_word_frame(
    offset: u32,
    after: bool,
    words: *const WordBoundary,
    count: usize,
    frame: &mut u32,
) -> bool {
    if words.is_null() || count == 0 || count > omnivox_tts::helper_protocol::MAX_HELPER_MARKERS {
        return false;
    }
    let affinity = if after {
        omnivox_tts::AnchorAffinity::After
    } else {
        omnivox_tts::AnchorAffinity::Before
    };
    let words = slice::from_raw_parts(words, count)
        .iter()
        .map(|w| (w.offset, u64::from(w.frame)));
    let Some(found) = omnivox_tts::synthesis::word_boundary_frame(offset, affinity, words) else {
        return false;
    };
    *frame = found as u32;
    true
}

#[repr(C)]
struct WordBoundary {
    offset: u32,
    frame: u32,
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
extern "C" fn ov_ios_mix_set_loudness(clock: &mut MixClock, db: u8) {
    clock.loudness.set(db);
}

#[no_mangle]
extern "C" fn ov_ios_presentation_set_loudness(
    plan: &mut crate::presentation::Presentation,
    db: u8,
) {
    plan.loudness.set(db);
}

#[no_mangle]
extern "C" fn ov_ios_mix_new() -> *mut MixClock {
    Box::into_raw(Box::default())
}

#[no_mangle]
unsafe extern "C" fn ov_ios_mix_free(clock: *mut MixClock) {
    drop(Box::from_raw(clock));
}

#[no_mangle]
unsafe extern "C" fn ov_ios_mix_begin_voice(
    clock: &mut MixClock,
    master: f32,
    channel: *const c_char,
    effects: *const c_char,
) -> bool {
    if channel.is_null() || effects.is_null() {
        return false;
    }
    let Some(channel) = CStr::from_ptr(channel)
        .to_str()
        .ok()
        .and_then(omnivox_core::ChannelMode::parse)
    else {
        return false;
    };
    let bytes = CStr::from_ptr(effects).to_bytes();
    let style = if bytes.is_empty() {
        Default::default()
    } else if bytes.len() <= 2048 {
        let Ok(style) = serde_json::from_slice(bytes) else {
            return false;
        };
        style
    } else {
        return false;
    };
    clock.begin_voice(master, channel, &style)
}

#[no_mangle]
extern "C" fn ov_ios_mix_tone(
    clock: &mut MixClock,
    insert: bool,
    hz: f32,
    ms: u32,
    gain: f32,
    token: &CancellationToken,
) -> bool {
    clock.tone(insert, hz, ms, gain, token).is_some()
}

#[no_mangle]
unsafe extern "C" fn ov_ios_mix_speech(
    clock: &mut MixClock,
    samples: *const f32,
    count: usize,
    rate: u32,
    channels: u16,
    end: bool,
    token: &CancellationToken,
) -> *mut AudioBuffer {
    if count > 384000 || (count != 0 && samples.is_null()) {
        return ptr::null_mut();
    }
    let input = if count == 0 {
        &[]
    } else {
        slice::from_raw_parts(samples, count)
    };
    clock
        .speech(input, rate, channels, end, token)
        .map_or(ptr::null_mut(), |pcm| Box::into_raw(Box::new(pcm)))
}

#[no_mangle]
unsafe extern "C" fn ov_ios_mix_finish(
    clock: &mut MixClock,
    play_pending: bool,
    tail: *mut *mut AudioBuffer,
    token: &CancellationToken,
) -> *mut AudioBuffer {
    if tail.is_null() {
        return ptr::null_mut();
    }
    *tail = ptr::null_mut();
    if token.is_cancelled() {
        return ptr::null_mut();
    }
    let Some(window) = clock.finish(play_pending) else {
        return ptr::null_mut();
    };
    if let Some(audio) = window.overlay_tail {
        *tail = Box::into_raw(Box::new(audio));
    }
    Box::into_raw(Box::new(window.audio))
}

#[no_mangle]
unsafe extern "C" fn ov_ios_mix_marked(
    clock: &mut MixClock,
    samples: *const f32,
    count: usize,
    rate: u32,
    channels: u16,
    marks: *const ToneMark,
    mark_count: usize,
    token: &CancellationToken,
) -> *mut AudioBuffer {
    if samples.is_null()
        || count == 0
        || count > 16 * 1024 * 1024
        || mark_count > 512
        || (mark_count != 0 && marks.is_null())
    {
        return ptr::null_mut();
    }
    let marks = if mark_count == 0 {
        &[]
    } else {
        slice::from_raw_parts(marks, mark_count)
    };
    clock
        .marked(
            slice::from_raw_parts(samples, count),
            rate,
            channels,
            marks,
            token,
        )
        .map_or(ptr::null_mut(), |pcm| Box::into_raw(Box::new(pcm)))
}

#[no_mangle]
extern "C" fn ov_ios_cancel(token: &CancellationToken) {
    token.cancel();
}

#[no_mangle]
unsafe extern "C" fn ov_ios_token_free(token: *mut CancellationToken) {
    drop(Box::from_raw(token));
}

unsafe fn tone_recipe(json: *const c_char) -> Option<super::mix::ToneRecipe> {
    if json.is_null() {
        return None;
    }
    let bytes = CStr::from_ptr(json).to_bytes();
    if bytes.len() > 2048 {
        return None;
    }
    serde_json::from_slice(bytes).ok()
}

#[no_mangle]
unsafe extern "C" fn ov_ios_shaped_tone(
    json: *const c_char,
    token: &CancellationToken,
) -> *mut AudioBuffer {
    tone_recipe(json)
        .and_then(|recipe| recipe.render(token))
        .map_or(ptr::null_mut(), |pcm| Box::into_raw(Box::new(pcm)))
}

#[no_mangle]
unsafe extern "C" fn ov_ios_mix_shaped_tone(
    clock: &mut MixClock,
    insert: bool,
    json: *const c_char,
    token: &CancellationToken,
) -> bool {
    tone_recipe(json).is_some_and(|recipe| clock.shaped_tone(insert, &recipe, token).is_some())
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

use super::presentation::{AnchorFrame, Presentation};

fn owned_string(s: Option<String>) -> *mut c_char {
    s.and_then(|s| CString::new(s).ok())
        .map_or(ptr::null_mut(), CString::into_raw)
}

#[no_mangle]
extern "C" fn ov_ios_take_presentation(worker: &mut Worker) -> *mut Presentation {
    worker
        .timelines
        .ready
        .take()
        .map_or(ptr::null_mut(), Box::into_raw)
}
// Transfer before rendering. Only the playback owner touches the evidence.
use super::presentation::preview::Preview;
#[no_mangle]
extern "C" fn ov_ios_take_preview(plan: &mut Presentation) -> *mut Preview {
    plan.preview.take().map_or(ptr::null_mut(), Box::into_raw)
}
#[no_mangle]
extern "C" fn ov_ios_preview_accepted(preview: &mut Preview) {
    preview.accepted();
}
#[no_mangle]
extern "C" fn ov_ios_preview_started(preview: &Preview) {
    preview.started();
}
#[no_mangle]
unsafe extern "C" fn ov_ios_preview_finish(ptr: *mut Preview, status: u8) -> *mut c_char {
    use omnivox_tts::control::PreviewStatus;
    let preview = Box::from_raw(ptr);
    let (status, reason) = match status {
        0 => (PreviewStatus::Completed, None),
        1 => (
            PreviewStatus::Failed,
            Some("The selected voice could not play the preview".into()),
        ),
        _ => (PreviewStatus::Cancelled, None),
    };
    owned_string(Some(preview.finish(status, reason)))
}
#[no_mangle]
unsafe extern "C" fn ov_ios_preview_free(ptr: *mut Preview) {
    drop(Box::from_raw(ptr));
}
#[no_mangle]
extern "C" fn ov_ios_parts_remaining(worker: &mut Worker) -> i32 {
    worker.timelines.expire();
    worker
        .timelines
        .remaining()
        .map_or(-1, |d| d.as_millis() as i32 + 1)
}
#[no_mangle]
extern "C" fn ov_ios_take_notice(worker: &mut Worker) -> *mut c_char {
    owned_string(worker.timelines.notices.pop_front())
}
#[no_mangle]
unsafe extern "C" fn ov_ios_presentation_free(ptr: *mut Presentation) {
    drop(Box::from_raw(ptr));
}
type VoiceLookup = extern "C" fn(*mut std::ffi::c_void, *const u8, usize, *const u8, usize) -> bool;

#[no_mangle]
extern "C" fn ov_ios_bind_voices(
    plan: &mut Presentation,
    preview: Option<&mut Preview>,
    context: *mut std::ffi::c_void,
    lookup: VoiceLookup,
) -> bool {
    plan.bind_voices(preview, |engine, voice| {
        lookup(
            context,
            engine.as_ptr(),
            engine.len(),
            voice.as_ptr(),
            voice.len(),
        )
    })
    .is_some()
}
#[no_mangle]
extern "C" fn ov_ios_prepare_presentation(
    plan: &mut Presentation,
    bundle: &AudioFileLoader,
    personal: Option<&AudioFileLoader>,
    token: &CancellationToken,
) -> *mut c_char {
    owned_string(plan.prepare(bundle, personal, token))
}
#[no_mangle]
unsafe extern "C" fn ov_ios_render_presentation(
    plan: &mut Presentation,
    pcm: *const f32,
    count: usize,
    rate: u32,
    channels: u16,
    anchors: *const AnchorFrame,
    anchor_count: usize,
    token: &CancellationToken,
) -> *mut AudioBuffer {
    if pcm.is_null()
        || count == 0
        || count > 16 * 1024 * 1024
        || anchor_count > omnivox_audio::MAX_TIMELINE_ACTIONS_PER_WINDOW
        || (anchor_count > 0 && anchors.is_null())
    {
        return ptr::null_mut();
    }
    let anchors = if anchor_count == 0 {
        &[]
    } else {
        slice::from_raw_parts(anchors, anchor_count)
    };
    plan.render(
        slice::from_raw_parts(pcm, count),
        rate,
        channels,
        anchors,
        token,
    )
    .map_or(ptr::null_mut(), |v| Box::into_raw(Box::new(v)))
}
#[no_mangle]
extern "C" fn ov_ios_playback_events(plan: &mut Presentation) -> *mut c_char {
    owned_string(serde_json::to_string(&std::mem::take(&mut plan.events)).ok())
}
#[no_mangle]
extern "C" fn ov_ios_presentation_tail(plan: &mut Presentation) -> *mut AudioBuffer {
    plan.tail
        .take()
        .map_or(ptr::null_mut(), |v| Box::into_raw(Box::new(v)))
}
