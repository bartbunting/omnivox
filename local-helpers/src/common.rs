//! The local helpers share host and PCM handling. Each executable links one synth.
mod stream;
#[cfg(test)]
pub mod tests;

use omnivox_tts::contracts::{
    buffered_post_synthesis_dimensions, AcssCapabilities, AnchorSupport, AudioOutputMode,
    Availability, CancellationSupport, ConcurrencyModel, EngineCapabilities, EngineDescriptor,
    EngineHealth, MarkerCapabilities, PhysicalVoiceId, TextRepertoire, VoiceDescriptor,
    VoiceGender,
};
use omnivox_tts::{
    SynthesisCancellationToken, SynthesisRequest, SynthesisResult, SynthesisStreamCompletion,
    SynthesisStreamSink, SynthesisStreamStart, TtsEngine, TtsError, VoiceInfo, VoiceQuality,
};
use std::sync::{Arc, Mutex};
pub use stream::Stream;

pub fn failed(error: impl std::fmt::Display) -> TtsError {
    TtsError::SynthesisFailed(error.to_string())
}

pub trait Synth: Send + Sync + 'static {
    const ID: &'static str;
    const NAME: &'static str;
    const VERSION: &'static str;
    const RATE: u32;
    const VOICES: &'static [(&'static str, &'static str, Option<VoiceGender>)];
    const REPERTOIRE: TextRepertoire;
    const ANCHORS: AnchorSupport;
    const WORDS: bool = false;
    const PITCH_RANGE: bool = true;

    fn render(
        &self,
        request: &SynthesisRequest,
        preset: usize,
        output: &mut Stream<'_>,
    ) -> Result<(), TtsError>;

    /// Interrupt work which can block before the next PCM callback.
    fn interrupt(&self) {}
}

pub struct Engine<S> {
    synth: S,
    active: Mutex<Option<SynthesisCancellationToken>>,
}

impl<S: Synth> Engine<S> {
    pub fn new(synth: S) -> Self {
        Self {
            synth,
            active: Mutex::new(None),
        }
    }

    fn controls() -> AcssCapabilities {
        AcssCapabilities {
            rate: true,
            average_pitch: true,
            pitch_range: S::PITCH_RANGE,
            volume: true,
            ..Default::default()
        }
    }

    fn stream(
        &self,
        request: &SynthesisRequest,
        sink: &mut dyn SynthesisStreamSink,
        cancel: &SynthesisCancellationToken,
    ) -> Result<SynthesisStreamCompletion, TtsError> {
        let id = request.voice_id_for_engine(S::ID)?;
        let preset = S::VOICES
            .iter()
            .position(|v| v.0 == id)
            .ok_or_else(|| TtsError::VoiceNotFound(id.to_owned()))?;
        let settings = &request.settings;
        if !settings.pitch.is_finite()
            || !settings.volume.is_finite()
            || request
                .normalized_acss
                .pitch_range
                .is_some_and(|r| !r.is_finite())
        {
            return Err(TtsError::InvalidParameter(
                "non-finite voice settings".into(),
            ));
        }
        if request.text.contains('\0') || !S::REPERTOIRE.supports_text(&request.text) {
            return Err(TtsError::InvalidParameter(
                "unsupported text for this voice".into(),
            ));
        }
        let mut output = Stream::new(request, sink, cancel, S::RATE, S::ANCHORS)?;
        output.start(SynthesisStreamStart {
            engine_id: S::ID.to_owned(),
            actual_voice: Some(PhysicalVoiceId::new(S::ID, id)),
            degraded_acss: request
                .normalized_acss
                .clone()
                .degrade_for(&Self::controls())
                .omitted,
        })?;
        self.synth.render(request, preset, &mut output)?;
        output.finish()
    }
}

impl<S: Synth> TtsEngine for Engine<S> {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: S::ID.to_owned(),
            display_name: S::NAME.to_owned(),
            version: Some(S::VERSION.to_owned()),
            availability: Availability::Available,
            health: EngineHealth::Healthy,
            capabilities: EngineCapabilities {
                acss: Self::controls(),
                audio_output: AudioOutputMode::StreamingPcm,
                cancellation: CancellationSupport::SynthesisAndPlayback,
                concurrency: ConcurrencyModel::Serialized,
                markers: MarkerCapabilities {
                    requested_anchors: S::ANCHORS,
                    word: S::WORDS,
                    ..Default::default()
                },
                language_switching: false,
                text_repertoire: S::REPERTOIRE,
                post_synthesis_dimensions: buffered_post_synthesis_dimensions(),
                native_extensions: vec![],
            },
            default_voice_id: Some(S::VOICES[0].0.into()),
            voices: S::VOICES
                .iter()
                .map(|&(id, name, gender)| VoiceDescriptor {
                    id: PhysicalVoiceId::new(S::ID, id),
                    display_name: name.into(),
                    language: Some("en-US".into()),
                    gender,
                    quality: VoiceQuality::Compact,
                    availability: Availability::Available,
                })
                .collect(),
            espeak_variants: vec![],
        }
    }

    fn synthesize(&self, request: &SynthesisRequest) -> Result<SynthesisResult, TtsError> {
        let mut collector = stream::Collector::default();
        self.synthesize_stream(request, &mut collector)?;
        let result = collector.0.ok_or_else(|| failed("missing stream start"))?;
        result.validate(request)?;
        Ok(result)
    }

    fn synthesize_stream(
        &self,
        request: &SynthesisRequest,
        sink: &mut dyn SynthesisStreamSink,
    ) -> Result<SynthesisStreamCompletion, TtsError> {
        let token = request.cancellation.clone().unwrap_or_default();
        {
            let mut active = self.active.lock().map_err(failed)?;
            if active.is_some() {
                return Err(failed("synthesis already in progress"));
            }
            *active = Some(token.clone());
        }
        let result = self.stream(request, sink, &token);
        self.active.lock().map_err(failed)?.take();
        result
    }

    fn stop(&self) {
        if let Ok(active) = self.active.lock() {
            if let Some(token) = active.as_ref() {
                token.cancel();
                self.synth.interrupt();
            }
        }
    }

    fn is_speaking(&self) -> bool {
        self.active.lock().is_ok_and(|state| state.is_some())
    }

    fn available_voices(&self) -> Vec<VoiceInfo> {
        S::VOICES
            .iter()
            .map(|&(id, name, _)| VoiceInfo {
                identifier: id.into(),
                name: name.into(),
                language: "en-US".into(),
                quality: VoiceQuality::Compact,
            })
            .collect()
    }

    fn voice_info(&self, identifier: &str) -> Option<VoiceInfo> {
        self.available_voices()
            .into_iter()
            .find(|v| v.identifier == identifier || v.name == identifier)
    }
}

pub fn run<S: Synth>(synth: S) -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args_os().len() != 1 {
        return Err("this helper takes no launch arguments".into());
    }
    omnivox_helper_host::run_stdio(
        Arc::new(Engine::new(synth)),
        format!("Omnivox {} helper", S::NAME),
        env!("CARGO_PKG_VERSION"),
    )?;
    Ok(())
}
