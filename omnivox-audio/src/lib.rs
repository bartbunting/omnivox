//! Omnivox Audio Library
//!
//! Audio processing pipeline for the Omnivox speech server.
//! Provides buffer management, tone generation, file loading,
//! post-processing effects, and audio output.

pub mod buffer;
pub mod cancellation;
#[cfg(all(
    not(target_os = "ios"),
    any(windows, target_os = "macos", target_os = "linux", test)
))]
mod device;
#[cfg(not(target_os = "ios"))]
mod device_catalogue;
pub mod effects;
pub mod loader;
#[cfg(not(target_os = "ios"))]
pub mod output;
pub mod pipeline;
pub mod post_synthesis;
pub mod progressive_pcm;
#[cfg(target_os = "linux")]
mod pulse;
#[cfg(not(target_os = "ios"))]
mod rodio_output;
pub mod timeline;
pub mod tone;

pub use buffer::AudioBuffer;
pub use cancellation::CancellationToken;
#[cfg(not(target_os = "ios"))]
pub use device_catalogue::{
    output_device_host_scope, output_device_scope_for, output_devices, output_devices_for,
};
pub use effects::{
    ChannelRouter, ProgressiveSilenceTrimmer, SilenceTrimReport, SilenceTrimmer, VolumeAdjust,
};
pub use loader::{
    AudioFileLoader, MAX_AUDIO_CACHE_ENTRIES, MAX_AUDIO_CACHE_SAMPLES, MAX_AUDIO_DURATION_SECS,
    MAX_AUDIO_FILE_BYTES,
};
#[cfg(not(target_os = "ios"))]
pub use output::{
    AudioBackend, AudioControl, AudioOutput, AudioStreams, PlaybackCue, PlaybackStatus,
    PlaybackTicket, ProgressivePlaybackProducer, StreamType,
};
pub use pipeline::{AudioEffect, AudioPipeline};
pub use post_synthesis::{
    PostSynthesisParameters, PostSynthesisProcessor, ProcessedEffectWindow,
    EFFECT_BOUNDARY_RAMP_FRAMES, MAX_EFFECT_TAIL_FRAMES,
};
pub use progressive_pcm::ProgressivePcmCanonicalizer;
pub use timeline::{
    PreparedAudioResource, RenderedSemanticEvent, RenderedTimelineWindow,
    SharedPreparedAudioResource, TimelineAudioRenderer, MAX_TIMELINE_ACTIONS_PER_WINDOW,
    MAX_TIMELINE_RENDER_FRAMES,
};
pub use tone::ToneGenerator;

use thiserror::Error;

/// Audio processing errors
#[derive(Debug, Error)]
pub enum AudioError {
    #[error("Audio preparation cancelled")]
    Cancelled,

    #[error("Invalid buffer format: {0}")]
    InvalidFormat(String),

    #[error("File not found: {0}")]
    FileNotFound(String),

    #[error("Decode error: {0}")]
    DecodeError(String),

    #[error("Playback error: {0}")]
    PlaybackError(String),

    #[error("Device not found: {0}")]
    DeviceNotFound(String),

    #[error("Effect error: {0}")]
    EffectError(String),

    #[error("Timeline render error: {0}")]
    TimelineError(String),
}
