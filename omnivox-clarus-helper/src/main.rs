//! Clarus lives entirely inside this helper. No ECI, SSML or annotation input.
mod native;
mod parameters;
mod settings;
mod stream;

use omnivox_helper_host::run_stdio_with_parameters;
use omnivox_tts::contracts::{
    buffered_post_synthesis_dimensions, AcssCapabilities, AnchorSupport, AudioOutputMode,
    Availability, CancellationSupport, ConcurrencyModel, EngineCapabilities, EngineDescriptor,
    EngineHealth, MarkerCapabilities, PhysicalVoiceId, TextRepertoire, VoiceDescriptor,
    VoiceGender,
};
use omnivox_tts::engine_parameters::{CatalogueError, CatalogueQuery, CatalogueResult};
use omnivox_tts::helper_protocol::parameters::{
    ExplanationResult, ExplanationSource, NativeApplication, VoiceParameters,
};
use omnivox_tts::{
    SynthesisRequest, SynthesisResult, SynthesisStreamCompletion, SynthesisStreamSink,
    SynthesisStreamStart, TtsEngine, TtsError, VoiceInfo, VoiceQuality,
};
use settings::{Options, Settings};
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
    defaults: Settings,
    parameters: parameters::ParameterState,
}

impl Clarus {
    fn new(defaults: Settings) -> Self {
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
                version: Some(format!(
                    "{} (clarity {}, {} Hz)",
                    native::version(),
                    defaults.clarity.name(),
                    defaults.sample_rate()
                )),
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
            defaults,
            parameters: parameters::ParameterState::new(defaults),
        }
    }

    fn selection(&self, id: &str) -> Result<&VoiceDescriptor, TtsError> {
        self.descriptor
            .voices
            .iter()
            .find(|v| v.id.voice_id == id)
            .ok_or_else(|| TtsError::VoiceNotFound(id.to_owned()))
    }

    fn stream(
        &self,
        request: &SynthesisRequest,
        sink: &mut dyn SynthesisStreamSink,
        style: Settings,
        applied: impl FnOnce(),
    ) -> Result<SynthesisStreamCompletion, TtsError> {
        let id = request.voice_id_for_engine(ID)?;
        let voice = self.selection(id)?;
        let language = voice
            .language
            .as_deref()
            .ok_or_else(|| failed("missing language"))?;
        let (_, preset) = id.split_once(':').ok_or_else(|| failed("missing preset"))?;
        let mut stream = stream::Capture::new(request, sink, style.sample_rate())?;
        self.runtime
            .render(request, language, preset, style, &mut stream, |stream| {
                // The native setters have succeeded. Helper 6 requires a receipt
                // before start, including when a request carries only anchors.
                applied();
                stream.start(SynthesisStreamStart {
                    engine_id: ID.to_owned(),
                    actual_voice: Some(voice.id.clone()),
                    degraded_acss: request
                        .normalized_acss
                        .clone()
                        .degrade_for(&self.descriptor.capabilities.acss)
                        .omitted,
                })
            })?;
        stream.finish()
    }

    fn buffered(
        &self,
        request: &SynthesisRequest,
        style: Settings,
    ) -> Result<SynthesisResult, TtsError> {
        let mut sink = stream::Collector::default();
        self.stream(request, &mut sink, style, || {})?;
        let result = sink.0.ok_or_else(|| failed("missing stream start"))?;
        result.validate(request)?;
        Ok(result)
    }
}

impl TtsEngine for Clarus {
    fn descriptor(&self) -> EngineDescriptor {
        self.descriptor.clone()
    }

    fn synthesize(&self, request: &SynthesisRequest) -> Result<SynthesisResult, TtsError> {
        self.buffered(request, self.defaults)
    }

    fn synthesize_stream(
        &self,
        request: &SynthesisRequest,
        sink: &mut dyn SynthesisStreamSink,
    ) -> Result<SynthesisStreamCompletion, TtsError> {
        self.stream(request, sink, self.defaults, || {})
    }

    fn engine_parameters(&self, query: CatalogueQuery) -> Result<CatalogueResult, CatalogueError> {
        self.parameters.query(self, query)
    }

    fn explain_voice_parameters(
        &self,
        source: ExplanationSource,
    ) -> Result<ExplanationResult, CatalogueError> {
        self.parameters.explain(self, source)
    }

    fn synthesize_with_parameters(
        &self,
        request: &SynthesisRequest,
        parameters: &VoiceParameters,
    ) -> Result<(SynthesisResult, NativeApplication), TtsError> {
        let prepared = self.parameters.prepare(self, request, parameters)?;
        let result = self.buffered(request, prepared.style)?;
        Ok((result, self.parameters.applied(&prepared)))
    }

    fn synthesize_stream_with_parameters(
        &self,
        request: &SynthesisRequest,
        parameters: &VoiceParameters,
        sink: &mut dyn SynthesisStreamSink,
        application: &mut dyn FnMut(&NativeApplication),
    ) -> Result<SynthesisStreamCompletion, TtsError> {
        let prepared = self.parameters.prepare(self, request, parameters)?;
        self.stream(request, sink, prepared.style, || {
            application(&self.parameters.applied(&prepared))
        })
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
    let options = Options::parse(std::env::args().skip(1))?;
    if let Some(language) = options.preload {
        if let Err(error) = std::thread::Builder::new()
            .name("clarus-preload".into())
            .spawn(move || {
                if let Err(error) = native::preload(language) {
                    eprintln!("Clarus language preload failed: {error}");
                }
            })
        {
            // Preloading is optional. First use still opens the language.
            eprintln!("Clarus could not start language preload: {error}");
        }
    }
    run_stdio_with_parameters(
        Arc::new(Clarus::new(options.defaults)),
        "Omnivox Clarus helper",
        env!("CARGO_PKG_VERSION"),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
