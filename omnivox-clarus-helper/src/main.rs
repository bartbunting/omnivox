//! Clarus lives entirely inside this helper. No ECI, SSML or annotation input.
mod native;
mod stream;

use omnivox_helper_host::run_stdio;
use omnivox_tts::contracts::{
    buffered_post_synthesis_dimensions, AcssCapabilities, AnchorSupport, AudioOutputMode,
    Availability, CancellationSupport, ConcurrencyModel, EngineCapabilities, EngineDescriptor,
    EngineHealth, MarkerCapabilities, PhysicalVoiceId, TextRepertoire, VoiceDescriptor,
    VoiceGender,
};
use omnivox_tts::{
    SynthesisRequest, SynthesisResult, SynthesisStreamCompletion, SynthesisStreamSink,
    SynthesisStreamStart, TtsEngine, TtsError, VoiceInfo, VoiceQuality,
};
use std::sync::Arc;

const ID: &str = "clarus";
// Even looking up a single native preset unpacks its dictionary. Keep the
// inventory independent of synthesis and check it against every pack in CI.
// The bridge checks the exact tag and preset again before rendering.
const LANGUAGES: [&str; 15] = [
    "en-US", "en-GB", "de-DE", "es-ES", "es-MX", "fr-FR", "fr-CA", "it-IT", "pl-PL", "ja-JP",
    "fi-FI", "pt-BR", "ko-KR", "zh-CN", "zh-TW",
];
const PRESETS: [(&str, &str, VoiceGender); 8] = [
    ("adult-male-1", "Adult Male 1", VoiceGender::Male),
    ("adult-female-1", "Adult Female 1", VoiceGender::Female),
    ("child-1", "Child 1", VoiceGender::Female),
    ("adult-male-2", "Adult Male 2", VoiceGender::Male),
    ("adult-male-3", "Adult Male 3", VoiceGender::Male),
    ("adult-female-2", "Adult Female 2", VoiceGender::Female),
    ("elderly-female-1", "Elderly Female 1", VoiceGender::Female),
    ("elderly-male-1", "Elderly Male 1", VoiceGender::Male),
];

fn failed(error: impl std::fmt::Display) -> TtsError {
    TtsError::SynthesisFailed(format!("Clarus: {error}"))
}

struct Clarus {
    descriptor: EngineDescriptor,
    runtime: native::Runtime,
    clarity: i32,
}

impl Clarus {
    fn new(clarity: i32) -> Self {
        let mut voices = Vec::with_capacity(LANGUAGES.len() * PRESETS.len());
        for tag in LANGUAGES {
            for (id, name, gender) in PRESETS {
                voices.push(VoiceDescriptor {
                    id: PhysicalVoiceId::new(ID, format!("{}:{id}", tag.to_ascii_lowercase())),
                    display_name: format!("Clarus {name} ({tag})"),
                    language: Some(tag.to_owned()),
                    gender: Some(gender),
                    quality: VoiceQuality::Compact,
                    availability: Availability::Available,
                });
            }
        }
        Self {
            descriptor: EngineDescriptor {
                id: ID.to_owned(),
                display_name: "Clarus".to_owned(),
                version: Some(format!("{} (clarity {clarity})", native::version())),
                availability: Availability::Available,
                health: EngineHealth::Healthy,
                capabilities: EngineCapabilities {
                    acss: AcssCapabilities {
                        rate: true,
                        average_pitch: true,
                        pitch_range: true,
                        volume: true,
                        ..AcssCapabilities::default()
                    },
                    audio_output: AudioOutputMode::StreamingPcm,
                    cancellation: CancellationSupport::SynthesisAndPlayback,
                    concurrency: ConcurrencyModel::Serialized,
                    markers: MarkerCapabilities {
                        requested_anchors: AnchorSupport::Exact,
                        ..Default::default()
                    },
                    language_switching: true,
                    text_repertoire: TextRepertoire::Unicode,
                    post_synthesis_dimensions: buffered_post_synthesis_dimensions(),
                    native_extensions: vec![],
                },
                default_voice_id: Some(voices[0].id.voice_id.clone()),
                voices,
                espeak_variants: vec![],
            },
            runtime: native::Runtime::default(),
            clarity,
        }
    }
}

impl TtsEngine for Clarus {
    fn descriptor(&self) -> EngineDescriptor {
        self.descriptor.clone()
    }

    fn synthesize(&self, request: &SynthesisRequest) -> Result<SynthesisResult, TtsError> {
        let mut sink = stream::Collector::default();
        self.synthesize_stream(request, &mut sink)?;
        let result = sink.0.ok_or_else(|| failed("missing stream start"))?;
        result.validate(request)?;
        Ok(result)
    }

    fn synthesize_stream(
        &self,
        request: &SynthesisRequest,
        sink: &mut dyn SynthesisStreamSink,
    ) -> Result<SynthesisStreamCompletion, TtsError> {
        let id = request.voice_id_for_engine(ID)?;
        let voice = self
            .descriptor
            .voices
            .iter()
            .find(|v| v.id.voice_id == id)
            .ok_or_else(|| TtsError::VoiceNotFound(id.to_owned()))?;
        let mut stream = stream::Capture::new(request, sink)?;
        stream.start(SynthesisStreamStart {
            engine_id: ID.to_owned(),
            actual_voice: Some(voice.id.clone()),
            degraded_acss: request
                .normalized_acss
                .clone()
                .degrade_for(&self.descriptor.capabilities.acss)
                .omitted,
        })?;
        if !request.text.is_empty() {
            let language = voice
                .language
                .as_deref()
                .ok_or_else(|| failed("missing language"))?;
            let (_, preset) = id.split_once(':').ok_or_else(|| failed("missing preset"))?;
            self.runtime
                .render(request, language, preset, self.clarity, &mut stream)?;
        }
        stream.finish()
    }

    fn stop(&self) {
        self.runtime.stop()
    }
    fn is_speaking(&self) -> bool {
        self.runtime.busy()
    }
    fn available_voices(&self) -> Vec<VoiceInfo> {
        self.descriptor
            .voices
            .iter()
            .map(|v| VoiceInfo {
                identifier: v.id.voice_id.clone(),
                name: v.display_name.clone(),
                language: v.language.clone().unwrap_or_default(),
                quality: v.quality,
            })
            .collect()
    }
    fn voice_info(&self, identifier: &str) -> Option<VoiceInfo> {
        self.available_voices()
            .into_iter()
            .find(|voice| voice.identifier == identifier || voice.name == identifier)
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let clarity = match args.as_slice() {
        [] => 0,
        [flag, level] if flag == "--clarity" && matches!(level.as_str(), "0" | "1" | "2") => {
            level.parse()?
        }
        _ => return Err("expected --clarity 0, 1 or 2".into()),
    };
    run_stdio(
        Arc::new(Clarus::new(clarity)),
        "Omnivox Clarus helper",
        env!("CARGO_PKG_VERSION"),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
