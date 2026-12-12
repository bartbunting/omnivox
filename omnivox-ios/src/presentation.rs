//! Admit Emacs presentations on the wire and render Apple speech on the desktop sample clock.
pub(crate) mod preview;
mod routes;
use super::{
    mix::canonical_voice, synthesis_settings, CommandId, LogicalVoiceBinding, Output, Receipts,
    Worker, ENGINE,
};
use omnivox_audio::{AudioBuffer, AudioFileLoader, CancellationToken, TimelineAudioRenderer};
use omnivox_core::{
    text::CapitalizationTone,
    timeline::{ResolvedTimelineAction, ScheduledTimeline},
    tone::ToneShape,
    TtsState,
};
use omnivox_tts::dispatch_effects::{DispatchEffects, EffectOwner};
use omnivox_tts::{
    contracts::{
        AcssCapabilities, AcssDimension, NormalizedAcss, PhysicalVoiceId, PostSynthesisStyle,
    },
    engine_voice_choices::{
        EngineLayeredVoiceDefinition, NativeCatalogueSnapshot, NativeChoiceExecution,
        ParameterKnowledge,
    },
    marker_protocol::{
        format_marker_event, MarkerEvent, MarkerEventEnvelope, VoiceChoiceApplied,
        NATIVE_VOICE_EVENT_PROTOCOL_VERSION, TIMELINE_EVENT_PROTOCOL_VERSION,
        VOICE_CHOICE_EVENT_PROTOCOL_VERSION,
    },
    native_synthesis::{degraded_application, NativeApplication, UnavailablePolicy},
    resolver::VoiceResolution,
    timeline_plan::{
        validate_presentation_timeline_action_windows,
        validate_presentation_timeline_v4_action_windows,
    },
    timeline_playback::{
        apply_tone_shapes, build_speech_output_pipeline, post_synthesis_parameters,
        prepare_mixed_timeline_spans, prepare_speech_timeline_actions,
        prepare_timeline_resources_with_loader, prepare_timeline_spans, speech_trimmer,
        PreparedTimelineStyle, TimelineChunkAction, MAX_PRESENTATION_DECODED_PCM_SAMPLES,
    },
    timeline_protocol::{
        PresentationDeliveryPolicy, PresentationSpeechSpan, PresentationTimelineEnvelope,
    },
    timeline_v4::{
        validate_palette_letter, LayeredSpeechSpan, MixedSpeechSpan, PresentationTimelineV4,
        TimelineDocument,
    },
    transaction::{
        MultipartTimelineAssembler, PreparedStructuredPresentation, PresentationGenerations,
        StructuredTimelineRejectionKind,
    },
    voice_choices::{
        AudioChoiceIdentity, ComposedVoiceStyle, LayeredVoiceDefinition, RegisteredVoiceDefinition,
    },
    voice_preview_v2::validate_audio_choice_identity,
    AnchorAffinity, AnchorResolution,
};
use routes::{FrozenRoutes, VoiceEnvironment};
use serde::Serialize;
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) struct Inbox {
    generations: PresentationGenerations,
    parts: Option<(Instant, MultipartTimelineAssembler)>,
    pub ready: Option<Box<Presentation>>,
    pub notices: VecDeque<String>,
}
impl Inbox {
    pub fn remaining(&self) -> Option<Duration> {
        self.parts
            .as_ref()
            .map(|(deadline, _)| deadline.saturating_duration_since(Instant::now()))
    }
    pub fn expire(&mut self) {
        if self.remaining() == Some(Duration::ZERO) {
            self.abort_parts(false);
        }
    }
    pub fn abort_parts(&mut self, cancelled: bool) {
        if let Some((_, parts)) = self.parts.take() {
            self.generations.commit(parts.generation());
            let receipts = Receipts::tracked(parts.dispatch_id());
            self.notices.push_back(if cancelled {
                receipts.cancelled
            } else {
                receipts.failed
            });
        }
    }
    fn part(&mut self, arg: &str) -> Option<PreparedStructuredPresentation> {
        if let Some((_, current)) = &mut self.parts {
            if current.push(arg).is_err() {
                let owner = (current.generation(), current.dispatch_id());
                self.abort_parts(false);
                let next = MultipartTimelineAssembler::start(arg).ok()?;
                if owner == (next.generation(), next.dispatch_id()) {
                    return None;
                }
                self.parts = Some((Instant::now() + Duration::from_secs(5), next));
            }
        } else {
            self.parts = Some((
                Instant::now() + Duration::from_secs(5),
                MultipartTimelineAssembler::start(arg).ok()?,
            ));
        }
        if !self.parts.as_ref()?.1.is_complete() {
            return None;
        }
        let (_, parts) = self.parts.take()?;
        let (generation, receipts) = (parts.generation(), Receipts::tracked(parts.dispatch_id()));
        match parts.finish(&self.generations) {
            Ok(Some(valid)) => Some(valid),
            result => {
                self.generations.commit(generation);
                self.notices.push_back(if result.is_ok() {
                    receipts.cancelled
                } else {
                    receipts.failed
                });
                None
            }
        }
    }
}

enum Execution {
    Legacy(PresentationTimelineEnvelope),
    Mixed(PresentationTimelineV4),
}

#[derive(Serialize)]
enum SpanVoice {
    Legacy {
        voice: Option<String>,
        acss: NormalizedAcss,
        effects: PostSynthesisStyle,
    },
    Layered(Box<LayeredVoice>),
}

#[derive(Serialize)]
struct LayeredVoice {
    acss: NormalizedAcss,
    effects: PostSynthesisStyle,
    receipt: VoiceChoiceApplied,
}

#[derive(Clone, Copy)]
enum VoiceDefinition<'a> {
    Common(&'a LayeredVoiceDefinition),
    Native(&'a EngineLayeredVoiceDefinition),
}

impl Worker {
    fn legacy_span_voice(&self, span: &PresentationSpeechSpan) -> SpanVoice {
        let (id, style) = self.registered_voice(span.logical_voice_id.as_deref());
        SpanVoice::Legacy {
            voice: self.voice_id(id),
            acss: style.map(|d| d.acss.clone()).unwrap_or_default(),
            effects: style.map(|d| d.effects.clone()).unwrap_or_default(),
        }
    }

    fn layered_span_voice(
        &self,
        span: &LayeredSpeechSpan,
        rate: f32,
        marker_version: u32,
    ) -> Option<SpanVoice> {
        let definition =
            self.logical
                .registered_definitions()
                .iter()
                .find_map(|def| match def {
                    RegisteredVoiceDefinition::Layered(v) if v.id == span.logical_voice_id => {
                        Some(VoiceDefinition::Common(v))
                    }
                    RegisteredVoiceDefinition::EngineLayered(v)
                        if v.id == span.logical_voice_id =>
                    {
                        Some(VoiceDefinition::Native(v))
                    }
                    _ => None,
                })?;
        let LogicalVoiceBinding::Resolved { resolution } = self
            .logical
            .bindings()
            .iter()
            .find(|binding| binding.logical_voice_id() == span.logical_voice_id)?
        else {
            return None;
        };
        self.voice_environment()
            .compose_voice(
                definition,
                resolution,
                span,
                rate,
                marker_version,
                UnavailablePolicy::CommonOnly,
            )
            .map(|voice| SpanVoice::Layered(Box::new(voice)))
    }

    fn voice_environment(&self) -> VoiceEnvironment<'_> {
        VoiceEnvironment {
            engine: &self.engine,
            generation: self.logical.generation(),
        }
    }
}

impl VoiceEnvironment<'_> {
    fn compose_voice(
        &self,
        definition: VoiceDefinition<'_>,
        resolution: &VoiceResolution,
        span: &LayeredSpeechSpan,
        rate: f32,
        marker_version: u32,
        policy: UnavailablePolicy,
    ) -> Option<LayeredVoice> {
        let (composed, native) = match definition {
            VoiceDefinition::Common(def) => {
                let index = def.selected_choice(resolution).ok()?;
                (
                    def.compose(index, &span.context, rate, span.placement.pan)
                        .ok()?,
                    None,
                )
            }
            VoiceDefinition::Native(def) => {
                let metadata = NativeCatalogueSnapshot::new(
                    std::slice::from_ref(self.engine),
                    &[ParameterKnowledge::Unavailable { engine_id: ENGINE }],
                )
                .ok()?;
                let prepared = def
                    .prepare(
                        resolution,
                        &span.context,
                        rate,
                        span.placement.pan,
                        &metadata,
                        policy,
                    )
                    .ok()?;
                let applied = match prepared.native {
                    NativeChoiceExecution::NotRequested => None,
                    NativeChoiceExecution::CommonOnly { reason } => {
                        Some(degraded_application(&reason).ok()?)
                    }
                    NativeChoiceExecution::Parameters(_) => return None,
                };
                (prepared.common, applied)
            }
        };
        self.finish_composition(composed, resolution, span, marker_version, native)
    }

    fn finish_composition(
        &self,
        composed: ComposedVoiceStyle,
        resolution: &VoiceResolution,
        span: &LayeredSpeechSpan,
        marker_version: u32,
        native: Option<NativeApplication>,
    ) -> Option<LayeredVoice> {
        let caps = &self.engine.capabilities;
        let acss = composed.acss.degrade_for(&caps.acss);
        let effects = composed
            .effects
            .degrade_for(&caps.post_synthesis_dimensions);
        let choice = AudioChoiceIdentity {
            choice_id: composed.choice_id,
            reason: resolution.reason.clone(),
            realized: resolution.realized.clone(),
            degraded_acss: acss.omitted,
            degraded_effects: effects.omitted,
        };
        validate_audio_choice_identity(&choice).ok()?;
        Some(LayeredVoice {
            acss: acss.style,
            effects: effects.style,
            receipt: VoiceChoiceApplied {
                utterance_id: 1,
                span_id: span.id,
                registry_generation: self.generation,
                logical_voice_id: span.logical_voice_id.clone(),
                choice,
                native_application: (marker_version == NATIVE_VOICE_EVENT_PROTOCOL_VERSION)
                    .then_some(native.map(Box::new)),
            },
        })
    }
}

impl Worker {
    pub(super) fn timeline_record(&mut self, arg: &str, command: CommandId) -> Option<Output> {
        let part = command == CommandId::EmacsvoxTimelinePart;
        let prepared = if part {
            self.timelines.part(arg)?
        } else {
            match self.timelines.generations.prepare_timeline(arg) {
                Ok(value) => value,
                Err(error) => {
                    let id = error.identity?;
                    let receipts = Receipts::tracked(id.dispatch_id());
                    return Some(Output::Reply {
                        line: if error.kind == StructuredTimelineRejectionKind::Stale {
                            receipts.cancelled
                        } else {
                            receipts.failed
                        },
                    });
                }
            }
        };
        let receipts = Receipts::tracked(prepared.timeline.dispatch_id());
        let document = prepared.timeline;
        let letter = command == CommandId::EmacsvoxLetter;
        let key = (document.effective_delivery_policy() == PresentationDeliveryPolicy::Replaceable)
            .then(|| {
                format!(
                    "{}:{}",
                    document.protocol_version(),
                    document.replacement_key().unwrap_or("")
                )
            });
        let Some((plan, bytes)) = self.admit_timeline(document, letter, None) else {
            return Some(Output::Reply {
                line: receipts.failed,
            });
        };
        self.timelines.generations.commit(prepared.generation);
        self.timelines.ready = Some(Box::new(plan));
        Some(Output::Timeline {
            interrupt: letter,
            key,
            bytes,
            receipts,
        })
    }

    fn admit_timeline(
        &self,
        document: TimelineDocument,
        isolated: bool,
        mut preview_voice: Option<SpanVoice>,
    ) -> Option<(Presentation, usize)> {
        let private = preview_voice.is_some();
        if !private {
            document.validate_voice_references(&self.logical).ok()?;
        }
        let mut state = self.state.clone();
        let letter = if isolated {
            validate_palette_letter(&document).ok()?;
            state.speech_rate = state.character_rate();
            Some(omnivox_core::text::prepare_isolated_letter(
                document.span_text(0)?,
            ))
        } else {
            None
        };
        // The audition worker advertises only the language contracts it can execute.
        if document.protocol_version() == 8 {
            return None;
        }
        let dispatch_id = document.dispatch_id();
        let mut bytes = match &document {
            TimelineDocument::Legacy(doc) => serde_json::to_vec(doc),
            TimelineDocument::Layered(doc) => serde_json::to_vec(doc),
            TimelineDocument::Native(doc) => serde_json::to_vec(doc),
            TimelineDocument::Rich(doc) => serde_json::to_vec(doc),
        }
        .ok()?
        .len();
        bytes = bytes.checked_add(self.route_snapshot_bytes)?;
        if bytes > 32 * 1024 * 1024 {
            return None;
        }
        let mut shapes = HashMap::new();
        let (document, marker_version) = match document {
            TimelineDocument::Legacy(doc) => {
                (Execution::Legacy(doc), TIMELINE_EVENT_PROTOCOL_VERSION)
            }
            TimelineDocument::Layered(doc) => {
                (Execution::Mixed(doc), VOICE_CHOICE_EVENT_PROTOCOL_VERSION)
            }
            TimelineDocument::Native(doc) => (
                Execution::Mixed(doc.into_execution()),
                NATIVE_VOICE_EVENT_PROTOCOL_VERSION,
            ),
            TimelineDocument::Rich(doc) => {
                let (native, tone_shapes) = doc.into_execution_parts();
                shapes = tone_shapes;
                (
                    Execution::Mixed(native.into_execution()),
                    NATIVE_VOICE_EVENT_PROTOCOL_VERSION,
                )
            }
        };
        let mut voices = Vec::new();
        // Charge frozen physical IDs and composed styles even when the wire only names a role.
        let mut retain = |voice: SpanVoice| -> Option<()> {
            bytes = bytes.checked_add(
                serde_json::to_vec(&voice)
                    .ok()?
                    .len()
                    .max(std::mem::size_of::<SpanVoice>()),
            )?;
            if bytes > 32 * 1024 * 1024 {
                return None;
            }
            voices.push(voice);
            Some(())
        };
        match &document {
            Execution::Legacy(doc) => {
                validate_presentation_timeline_action_windows(doc, &state).ok()?;
                for span in &doc.spans {
                    retain(self.legacy_span_voice(span))?;
                }
            }
            Execution::Mixed(doc) => {
                validate_presentation_timeline_v4_action_windows(doc, &state).ok()?;
                for span in &doc.spans {
                    let voice = match span {
                        MixedSpeechSpan::Legacy(span) => self.legacy_span_voice(span),
                        MixedSpeechSpan::Layered(span) | MixedSpeechSpan::EngineLayered(span) => {
                            match preview_voice.take() {
                                Some(voice) => voice,
                                None => self.layered_span_voice(
                                    span,
                                    state.speech_rate,
                                    marker_version,
                                )?,
                            }
                        }
                    };
                    retain(voice)?;
                }
            }
        };
        Some((
            Presentation {
                private,
                preview: None,
                dispatch_id,
                shapes,
                document: Some(document),
                routes: Some(FrozenRoutes::new(self)),
                missing_voices: Default::default(),
                state,
                marker_version,
                letter,
                capabilities: self.engine.capabilities.acss,
                voices,
                chunks: Vec::new(),
                next: 0,
                sequence: 0,
                renderer: Default::default(),
                effects: DispatchEffects::new(),
                loudness: Default::default(),
                events: Vec::new(),
                tail: None,
            },
            bytes,
        ))
    }
}

#[derive(Serialize)]
struct Anchor {
    offset: u32,
    after: bool,
}
#[derive(Serialize)]
struct VoiceChunk {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    unavailable: bool,
    kind: &'static str,
    text: String,
    voice: Option<String>,
    rate: f32,
    pitch: f32,
    gain: f32,
    anchors: Vec<Anchor>,
}
struct Chunk {
    voice: VoiceChunk,
    logical_voice: Option<String>,
    degraded: Vec<AcssDimension>,
    choice: Option<Arc<VoiceChoiceApplied>>,
    caps: Vec<CapitalizationTone>,
    actions: Vec<TimelineChunkAction>,
    style: PostSynthesisStyle,
}

impl Chunk {
    fn start_events(&self, uid: u64, frames: u64) -> impl Iterator<Item = MarkerEvent> {
        let started = MarkerEvent::UtteranceStarted {
            utterance_id: uid,
            text: self.voice.text.clone(),
            engine_id: ENGINE.into(),
            actual_voice: self
                .voice
                .voice
                .as_ref()
                .map(|id| PhysicalVoiceId::new(ENGINE, id)),
            logical_voice_id: self.logical_voice.clone(),
            sample_rate: 44100,
            frame_count: frames,
        };
        std::iter::once(started).chain(self.choice.as_deref().cloned().map(move |mut choice| {
            choice.utterance_id = uid;
            MarkerEvent::VoiceChoiceApplied(choice)
        }))
    }
}

#[repr(C)]
pub(super) struct AnchorFrame {
    pub frame: u32,
    pub precision: u8,
}
#[derive(Serialize)]
pub(super) struct PlayedEvent {
    pub frame: u64,
    pub line: String,
}
pub(super) struct Presentation {
    private: bool,
    pub(super) preview: Option<Box<preview::Preview>>,
    dispatch_id: u64,
    document: Option<Execution>,
    routes: Option<FrozenRoutes>,
    missing_voices: std::collections::HashSet<usize>,
    shapes: HashMap<String, ToneShape>,
    marker_version: u32,
    letter: Option<(String, bool)>,
    state: TtsState,
    capabilities: AcssCapabilities,
    voices: Vec<SpanVoice>,
    chunks: Vec<Chunk>,
    next: usize,
    sequence: u64,
    renderer: TimelineAudioRenderer,
    effects: DispatchEffects,
    pub(crate) loudness: crate::loudness::SpeechLoudness,
    pub events: Vec<PlayedEvent>,
    pub tail: Option<AudioBuffer>,
}

impl Presentation {
    pub fn prepare(
        &mut self,
        bundled: &AudioFileLoader,
        personal: Option<&AudioFileLoader>,
        token: &CancellationToken,
    ) -> Option<String> {
        let document = self.document.take()?;
        self.routes = None;
        let cancelled = || token.is_cancelled();
        let mut resources = prepare_timeline_resources_with_loader(
            match &document {
                Execution::Legacy(doc) => &doc.actions,
                Execution::Mixed(doc) => &doc.actions,
            },
            &self.state,
            MAX_PRESENTATION_DECODED_PCM_SAMPLES,
            &cancelled,
            &|path| {
                if path
                    .to_str()
                    .is_some_and(|id| id.starts_with("omnivox-icon:personal/"))
                {
                    if let Some(pcm) = personal.and_then(|l| l.load_shared(path).ok()) {
                        return Ok(pcm);
                    }
                }
                bundled.load_shared(path)
            },
        )
        .ok()?;
        apply_tone_shapes(&mut resources, &self.shapes).ok()?;
        let spans = match &document {
            Execution::Legacy(doc) => {
                prepare_timeline_spans(doc, &self.state, &resources, &cancelled)
            }
            Execution::Mixed(doc) => prepare_mixed_timeline_spans(
                doc,
                &self.state,
                &resources,
                self.letter.as_ref().map(|(text, _)| text.as_str()),
                &cancelled,
            ),
        }
        .ok()?;
        let mut active_effects =
            matches!(document, Execution::Mixed(_)).then(PostSynthesisStyle::default);
        for (index, (span, frozen)) in spans.into_iter().zip(self.voices.drain(..)).enumerate() {
            span.style.update_legacy_effects(&mut active_effects);
            let (voice, mut settings, degraded, choice, style) = match (span.style, frozen) {
                (
                    PreparedTimelineStyle::Legacy { acss, .. },
                    SpanVoice::Legacy {
                        voice,
                        acss: registered,
                        effects,
                    },
                ) => {
                    let applied = if acss == NormalizedAcss::default() {
                        registered
                    } else {
                        acss
                    }
                    .degrade_for(&self.capabilities);
                    let mut settings =
                        synthesis_settings(&self.state, voice.as_deref().unwrap_or_default());
                    settings.apply_normalized_acss(&applied.style);
                    (
                        voice,
                        settings,
                        applied.omitted,
                        None,
                        active_effects.clone().unwrap_or(effects),
                    )
                }
                (
                    PreparedTimelineStyle::Layered { .. }
                    | PreparedTimelineStyle::EngineLayered { .. },
                    SpanVoice::Layered(frozen),
                ) => {
                    let receipt = frozen.receipt;
                    let id = receipt.choice.realized.voice_id.clone();
                    let mut settings = omnivox_tts::TtsSettings {
                        rate: self.state.speech_rate,
                        voice: id.clone(),
                        ..Default::default()
                    };
                    settings.apply_normalized_acss(&frozen.acss);
                    (
                        Some(id),
                        settings,
                        receipt.choice.degraded_acss.clone(),
                        Some(Arc::new(receipt)),
                        frozen.effects,
                    )
                }
                _ => return None,
            };
            if self.letter.as_ref().is_some_and(|(_, upper)| *upper) {
                settings.pitch = self.state.capital_pitch.pitch_for(ENGINE, settings.pitch);
            }
            for (words, actions) in span.chunks.into_iter().zip(span.actions) {
                let anchors = words
                    .capitalization_tones
                    .iter()
                    .map(|t| Anchor {
                        offset: t.text_offset,
                        after: false,
                    })
                    .chain(actions.iter().map(|a| Anchor {
                        offset: a.text_offset,
                        after: a.affinity == AnchorAffinity::After,
                    }))
                    .collect();
                self.chunks.push(Chunk {
                    voice: VoiceChunk {
                        unavailable: self.missing_voices.contains(&index),
                        kind: "speech",
                        text: words.text,
                        voice: voice.clone(),
                        rate: settings.rate.clamp(0.0, 2.0),
                        pitch: settings.pitch.clamp(0.5, 2.0),
                        gain: settings.volume.clamp(0.0, 1.0),
                        anchors,
                    },
                    logical_voice: span.logical_voice_id.clone(),
                    degraded: degraded.clone(),
                    choice: choice.clone(),
                    actions,
                    caps: words.capitalization_tones,
                    style: style.clone(),
                });
            }
        }
        if !self.private && self.marker_version >= VOICE_CHOICE_EVENT_PROTOCOL_VERSION {
            // Include actual voice IDs and worst-width counters before requesting any Apple samples.
            for chunk in &self.chunks {
                chunk.voice.voice.as_ref()?;
                for event in chunk.start_events(u64::MAX, u64::MAX) {
                    format_marker_event(&MarkerEventEnvelope {
                        protocol_version: self.marker_version,
                        dispatch_id: self.dispatch_id,
                        sequence: u64::MAX,
                        event,
                    })
                    .ok()?;
                }
            }
        }
        serde_json::to_string(&self.chunks.iter().map(|c| &c.voice).collect::<Vec<_>>()).ok()
    }

    pub fn render(
        &mut self,
        samples: &[f32],
        rate: u32,
        channels: u16,
        positions: &[AnchorFrame],
        token: &CancellationToken,
    ) -> Option<AudioBuffer> {
        let chunk = self.chunks.get(self.next)?;
        if chunk.voice.unavailable {
            return None;
        }
        if chunk.voice.anchors.len() != positions.len() || samples.is_empty() {
            return None;
        }
        let cancelled = || token.is_cancelled();
        let last = self.next + 1 == self.chunks.len();
        let mut dry = canonical_voice(samples, rate, channels, token)?;
        let trim = speech_trimmer(&self.state, last)
            .process_with_report(&mut dry)
            .ok()?;
        build_speech_output_pipeline(&self.state)
            .process(&mut dry)
            .ok()?;
        self.loudness.apply(&mut dry);
        let (actions, resources) = prepare_speech_timeline_actions(
            &chunk.caps,
            &chunk.actions,
            &chunk.style,
            &self.state,
            &cancelled,
        )
        .ok()?;
        let owner = chunk
            .choice
            .as_ref()
            .map_or(EffectOwner::Legacy, |r| EffectOwner::Layered {
                registry_generation: r.registry_generation,
                logical_voice_id: r.logical_voice_id.clone(),
                choice_id: r.choice.choice_id.clone(),
                realized: r.choice.realized.clone(),
            });
        if let Some(tail) = self.effects.select(owner) {
            self.renderer.overlay_at_boundary(tail).ok()?;
        }
        let styled =
            self.effects
                .process_window(&dry, post_synthesis_parameters(&chunk.style), last);
        let frames = styled.audio.frame_count() as u64;
        let uid = self.next as u64 + 1;
        let mut markers = Vec::with_capacity(actions.len() + 2);
        let mut resolved = Vec::with_capacity(actions.len());
        for (action, mark) in actions.into_iter().zip(positions) {
            if mark.frame as usize > samples.len() / channels as usize {
                return None;
            }
            let resolution = match mark.precision {
                0 => AnchorResolution::Exact,
                1 => AnchorResolution::WordBoundary,
                2 => AnchorResolution::SpanBoundary,
                _ => return None,
            };
            let frame = (u64::from(mark.frame) * 44100 + u64::from(rate / 2)) / u64::from(rate);
            markers.push((
                0,
                MarkerEvent::TimelineActionResolved {
                    utterance_id: uid,
                    action_id: action.id.as_str().into(),
                    resolution,
                },
            ));
            resolved.push(ResolvedTimelineAction {
                action,
                source_frame: trim.map_frame_offset(frame).min(frames),
            });
        }
        if !chunk.degraded.is_empty() {
            markers.push((
                0,
                MarkerEvent::TimelineStyleDegraded {
                    utterance_id: uid,
                    degraded_acss: chunk.degraded.clone(),
                    degraded_effects: Vec::new(),
                },
            ));
        }
        let scheduled = ScheduledTimeline::build(frames, resolved).ok()?;
        let mut rendered = self
            .renderer
            .render_shared_window(&styled.audio, &scheduled, &resources, last)
            .ok()?;
        // A silent separator can still own markers. Give the phone player a
        // single stereo frame on which to acknowledge them after playback.
        if rendered.audio.is_empty() && chunk.voice.text.chars().all(char::is_whitespace) {
            rendered.audio.samples.extend_from_slice(&[0.0, 0.0]);
        }
        for event in rendered.semantic_events {
            markers.push((
                event.frame_offset,
                MarkerEvent::SemanticEventReached {
                    utterance_id: uid,
                    action_id: event.id.as_str().into(),
                },
            ));
        }
        if cancelled() {
            return None;
        }
        self.events.clear();
        if !self.private {
            let reached = chunk
                .start_events(uid, rendered.audio.frame_count() as u64)
                .map(|event| (0, event))
                .chain(markers);
            for (frame, event) in reached {
                self.sequence += 1;
                self.events.push(PlayedEvent {
                    frame,
                    line: format_marker_event(&MarkerEventEnvelope {
                        protocol_version: self.marker_version,
                        dispatch_id: self.dispatch_id,
                        sequence: self.sequence,
                        event,
                    })
                    .ok()?,
                });
            }
        }
        self.tail = match (rendered.overlay_tail, styled.tail) {
            (Some(mut overlay), Some(fx)) => {
                overlay
                    .samples
                    .resize(overlay.samples.len().max(fx.samples.len()), 0.0);
                for (s, f) in overlay.samples.iter_mut().zip(fx.samples) {
                    *s += f;
                }
                Some(overlay)
            }
            (a, b) => a.or(b),
        };
        if self
            .events
            .iter()
            .any(|event| event.line.len() + 2 > super::RECORD_LIMIT)
        {
            return None;
        }
        self.next += 1;
        Some(rendered.audio)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use omnivox_tts::timeline_protocol::{
        encode_presentation_timeline, PresentationTimelineEnvelope,
    };
    use serde_json::json;

    fn envelope(generation: u64, id: u64) -> PresentationTimelineEnvelope {
        serde_json::from_value(json!({
            "protocol_version":3, "generation":generation, "dispatch_id":id,
            "delivery_policy":"ordered", "spans":[{"id":1,"text":"TestCase"}]
        }))
        .unwrap()
    }

    fn parts(doc: &PresentationTimelineEnvelope) -> [String; 2] {
        let encoded = encode_presentation_timeline(doc).unwrap();
        let octets = serde_json::to_vec(doc).unwrap().len();
        let (first, second) = encoded.split_at(4 * (encoded.len() / 8));
        [first, second]
            .map(str::to_owned)
            .into_iter()
            .enumerate()
            .map(|(i, fragment)| {
                format!(
                    "emacsvox_timeline_part 3 {} {} {i} 2 {octets} {fragment}",
                    doc.generation, doc.dispatch_id
                )
            })
            .collect::<Vec<_>>()
            .try_into()
            .unwrap()
    }

    fn layered_worker() -> (Worker, serde_json::Value) {
        use omnivox_tts::control::{encode_request, ControlRequestEnvelope};
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../docs/protocol-fixtures/voice-choice-tuning.json"
        ))
        .unwrap();
        let mut registration = fixture["messages"]["registration"].clone();
        let choices = registration["definitions"][0]["definition"]["choices"]
            .as_array_mut()
            .unwrap();
        for choice in &mut choices[1..] {
            choice["selector"] = json!({"kind":"exact","engine_id":"ios","voice_id":"reed"});
        }
        let mut w = Worker::new();
        w.set_voices(
            serde_json::from_value(json!([
                {"id":"reed", "name":"Reed","language":"en-US","quality":"compact"},
                {"id":"other","name":"Other","language":"en-US","quality":"compact"}
            ]))
            .unwrap(),
            "other",
        );
        let request: ControlRequestEnvelope = serde_json::from_value(registration).unwrap();
        let Output::Reply { line } = w
            .record(&format!(
                "omnivox_control {}",
                encode_request(&request).unwrap()
            ))
            .unwrap()
        else {
            panic!("missing registration reply")
        };
        let response =
            omnivox_tts::control::decode_response(line.split_once(' ').unwrap().1).unwrap();
        assert!(matches!(
            response.response,
            omnivox_tts::control::ControlResponse::LogicalVoicesRegisteredV2 {
                registry_generation: 41,
                ..
            }
        ));
        w.record("tts_split_caps 0");
        (w, fixture["messages"]["timeline"].clone())
    }

    fn layered_record(doc: serde_json::Value, command: &str) -> String {
        let payload = omnivox_tts::timeline_v4::encode_timeline_v4(
            &serde_json::from_value(doc).unwrap(),
            false,
        )
        .unwrap();
        format!("{command} {payload}")
    }

    #[test]
    fn silent_separator_keeps_a_playback_frame_before_the_next_word() {
        let (mut worker, _) = layered_worker();
        let mut doc = envelope(1, 1);
        doc.spans[0].text = " ".into();
        let mut command = doc.spans[0].clone();
        command.id = 2;
        command.text = "Command".into();
        doc.spans.push(command);
        worker.record(&format!(
            "emacsvox_timeline {}",
            encode_presentation_timeline(&doc).unwrap()
        ));
        let mut plan = worker.timelines.ready.take().unwrap();
        let token = CancellationToken::new();
        plan.prepare(&AudioFileLoader::new(), None, &token).unwrap();
        let space = plan.render(&[0.0], 44100, 1, &[], &token).unwrap();
        assert_eq!(space.samples, [0.0, 0.0]);
        let word = plan.render(&[0.2; 240], 44100, 1, &[], &token).unwrap();
        assert!(word.samples.iter().any(|sample| *sample != 0.0));
    }

    #[test]
    fn voice_removal_is_bounded_and_uses_the_frozen_choice_for_audio_and_markers() {
        use omnivox_tts::control::{encode_request, ControlRequestEnvelope};
        use omnivox_tts::marker_protocol::decode_marker_event;
        let (mut worker, mut doc) = layered_worker();
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../docs/protocol-fixtures/voice-choice-tuning.json"
        ))
        .unwrap();
        let mut registration = fixture["messages"]["registration"].clone();
        registration["registry_generation"] = json!(42);
        let original = registration["definitions"][0]["definition"]["choices"][1].clone();
        let names = ["one", "two", "three", "four", "five"];
        let rows: Vec<_> = names
            .iter()
            .map(|name| {
                json!({
                    "id":name, "name":name, "language":"en-US", "quality":"compact"
                })
            })
            .collect();
        worker.set_voices(serde_json::from_value(json!(rows)).unwrap(), "one");
        registration["definitions"][0]["definition"]["choices"] = names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let mut entry = original.clone();
                entry["id"] = json!(name);
                entry["selector"] = json!({"kind":"exact","engine_id":"ios","voice_id":name});
                entry["adjustments"]["low_pass"] = json!({"op":"set","value":(i+1) as f32 / 10.0});
                entry
            })
            .collect();
        let request: ControlRequestEnvelope = serde_json::from_value(registration).unwrap();
        worker.control(&encode_request(&request).unwrap());
        doc["registry_generation"] = json!(42);
        doc["spans"].as_array_mut().unwrap().truncate(1);
        doc["spans"][0]["span"]["context"] = json!({});
        doc["actions"] = json!([]);
        let loader = AudioFileLoader::new();
        let token = CancellationToken::new();
        for (generation, available) in [(1, "four"), (2, "five")] {
            doc["generation"] = json!(generation);
            assert!(matches!(
                worker.record(&layered_record(doc.clone(), "emacsvox_timeline")),
                Some(Output::Timeline { .. })
            ));
            let mut plan = worker.timelines.ready.take().unwrap();
            if generation == 2 {
                worker.set_voices(vec![], "");
            }
            let mut probed = Vec::new();
            plan.bind_voices(None, |engine, id| {
                assert_eq!(engine, "ios");
                probed.push(id.to_owned());
                id == available
            })
            .unwrap();
            assert_eq!(probed, names[..4]);
            plan.prepare(&loader, None, &token).unwrap();
            assert!(plan
                .bind_voices(None, |_, _| panic!("late retry"))
                .is_none());
            if available == "four" {
                assert_eq!(plan.chunks[0].style.low_pass, Some(0.4));
                assert_eq!(plan.chunks[0].voice.voice.as_deref(), Some("four"));
                plan.render(&[0.2; 128], 44100, 1, &[], &token).unwrap();
                assert!(plan.events.iter().any(|event| matches!(
                    decode_marker_event(event.line.split_once(' ').unwrap().1).unwrap().event,
                    MarkerEvent::VoiceChoiceApplied(v) if v.choice.choice_id.as_deref() == Some("four")
                )));
            } else {
                assert!(plan.chunks[0].voice.unavailable);
                assert!(plan.render(&[0.2; 128], 44100, 1, &[], &token).is_none());
                assert!(plan.events.is_empty());
            }
        }
    }

    #[test]
    fn layered_line_freezes_the_actual_choice_and_reports_it_at_the_first_frame() {
        use omnivox_tts::marker_protocol::decode_marker_event;
        let (mut w, mut doc) = layered_worker();
        doc["spans"][0]["span"]["placement"]["pan"] = json!(1.0);
        let Output::Timeline {
            interrupt: false, ..
        } = w.record(&layered_record(doc, "emacsvox_timeline")).unwrap()
        else {
            panic!("not admitted")
        };
        let mut plan = w.timelines.ready.take().unwrap();
        w.record("tts_reset");
        let token = CancellationToken::new();
        let loader = AudioFileLoader::new();
        plan.prepare(&loader, None, &token).unwrap();
        assert_eq!(plan.chunks.len(), 4);
        assert_eq!(plan.chunks[0].voice.voice.as_deref(), Some("reed"));
        assert_eq!(plan.chunks[0].voice.rate, 1.5); // context clears the selected offset
        assert_eq!(plan.chunks[0].style.low_pass, Some(0.33));
        assert_eq!(plan.chunks[0].style.pan, Some(1.0));
        assert_eq!(plan.chunks[1].style.low_pass, Some(0.75));
        assert_eq!(plan.chunks[2].style.low_pass, Some(0.33));
        assert_eq!(plan.chunks[3].style, PostSynthesisStyle::default());
        assert!(plan.events.is_empty());
        let mut sequence = 0;
        for i in 0..4 {
            plan.render(&[0.15; 240], 44100, 1, &[], &token).unwrap();
            let events: Vec<_> = plan
                .events
                .iter()
                .map(|m| {
                    let e = decode_marker_event(m.line.split_once(' ').unwrap().1).unwrap();
                    sequence += 1;
                    assert_eq!((m.frame, e.protocol_version, e.sequence), (0, 3, sequence));
                    e.event
                })
                .collect();
            assert!(matches!(events[0], MarkerEvent::UtteranceStarted { .. }));
            if matches!(i, 0 | 2) {
                let MarkerEvent::VoiceChoiceApplied(receipt) = &events[1] else {
                    panic!("missing adjacent choice")
                };
                assert_eq!(
                    (
                        receipt.registry_generation,
                        receipt.span_id,
                        receipt.utterance_id
                    ),
                    (41, i + 1, i + 1)
                );
                assert_eq!(receipt.choice.choice_id.as_deref(), Some("eloquence-reed"));
                assert_eq!(receipt.choice.realized.voice_id, "reed");
                assert_eq!(
                    receipt.choice.reason,
                    omnivox_tts::resolver::ResolutionReason::ExplicitAlternative {
                        preference_index: 1
                    }
                );
                assert!(receipt
                    .choice
                    .degraded_acss
                    .contains(&AcssDimension::Richness));
            } else {
                assert!(!events
                    .iter()
                    .any(|e| matches!(e, MarkerEvent::VoiceChoiceApplied(_))));
            }
        }
    }

    #[test]
    fn a_voice_change_preserves_the_departing_echo_on_its_own_channels() {
        use omnivox_tts::control::{encode_request, ControlRequestEnvelope};
        let (mut worker, mut doc) = layered_worker();
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../docs/protocol-fixtures/voice-choice-tuning.json"
        ))
        .unwrap();
        let mut registration = fixture["messages"]["registration"].clone();
        let selector = json!({"kind":"exact", "engine_id":"ios", "voice_id":"reed"});
        let effects = serde_json::to_value(PostSynthesisStyle {
            pan: Some(0.05),
            reverb: Some(0.7),
            echo: Some(0.8),
            ..Default::default()
        })
        .unwrap();
        let named = &mut registration["definitions"][0]["definition"];
        named["choices"] = json!([{"id":"wet", "selector":selector, "adjustments":{}}]);
        named["shared"]["effects"] = effects.clone();
        let legacy = &mut registration["definitions"][1]["definition"];
        legacy["preferences"] = json!([selector]);
        legacy["effects"] = effects;
        registration["registry_generation"] = json!(42);
        let request: ControlRequestEnvelope = serde_json::from_value(registration).unwrap();
        worker.control(&encode_request(&request).unwrap());
        let token = CancellationToken::new();
        let prepare = |worker: &mut Worker, line: &str| {
            assert!(matches!(worker.record(line), Some(Output::Timeline { .. })));
            let mut plan = worker.timelines.ready.take().unwrap();
            plan.bind_voices(None, |engine, voice| engine == "ios" && voice == "reed")
                .unwrap();
            plan.prepare(&AudioFileLoader::new(), None, &token).unwrap();
            plan
        };
        let input = [0.1; 512];
        let mut older = envelope(1, 1);
        older.spans[0].text = "one".into();
        older.spans[0].logical_voice_id = Some("voice-annotate".into());
        let mut single = prepare(
            &mut worker,
            &format!(
                "emacsvox_timeline {}",
                encode_presentation_timeline(&older).unwrap()
            ),
        );
        let wet = single.render(&input, 44100, 1, &[], &token).unwrap();
        let tail = single
            .tail
            .take()
            .expect("the registered legacy voice has an echo");
        assert!(tail.samples.iter().any(|v| v.abs() > 0.001));

        // A layered owner uses the same effect settings. Leaving it starts a
        // neutral legacy run, even when that role has its own registered echo.
        doc["generation"] = json!(2);
        doc["registry_generation"] = json!(42);
        doc["spans"].as_array_mut().unwrap().truncate(2);
        doc["spans"][0]["span"]["context"] = json!({});
        doc["spans"][0]["span"]["placement"] = json!({"pan":null});
        doc["spans"][1]["span"]["effects"] = json!({"mode":"retain"});
        let mut pair = prepare(&mut worker, &layered_record(doc, "emacsvox_timeline"));
        let first = pair.render(&input, 44100, 1, &[], &token).unwrap();
        assert_eq!(first.samples, wet.samples);
        let second = pair.render(&input, 44100, 1, &[], &token).unwrap();
        older.generation = 3;
        older.spans[0].effects = omnivox_tts::timeline_protocol::PresentationEffectDirective::End;
        let mut dry = prepare(
            &mut worker,
            &format!(
                "emacsvox_timeline {}",
                encode_presentation_timeline(&older).unwrap()
            ),
        );
        let neutral = dry.render(&input, 44100, 1, &[], &token).unwrap();
        assert!(dry.tail.is_none());
        assert_eq!(second.samples.len(), neutral.samples.len());
        for ((sample, dry), remaining) in second
            .samples
            .iter()
            .zip(neutral.samples)
            .zip(&tail.samples)
        {
            assert_eq!(*sample, (dry + remaining).clamp(-1.0, 1.0));
        }
        assert_eq!(
            pair.tail.unwrap().samples,
            tail.samples[second.samples.len()..]
        );
    }

    #[test]
    fn previews_lines_and_palette_letters_share_the_desktop_effect_tail() {
        use omnivox_tts::control::{decode_response, encode_request, ControlRequestEnvelope};
        use omnivox_tts::voice_choices::SharedVoiceStyle;
        let (mut worker, mut doc) = layered_worker();
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../docs/protocol-fixtures/voice-choice-tuning.json"
        ))
        .unwrap();
        let mut registration = fixture["messages"]["registration"].clone();
        let definition = &mut registration["definitions"][0]["definition"];
        let selector = json!({"kind":"exact","engine_id":"ios","voice_id":"reed"});
        definition["choices"] = json!([{"id":"reed","selector":selector,"adjustments":{}}]);
        definition["shared"] = serde_json::to_value(SharedVoiceStyle::default()).unwrap();
        let effects = json!({"reverb":0.65,"echo":0.8,"pan":0.25,"chorus":0.3});
        for (key, value) in effects.as_object().unwrap() {
            definition["shared"]["effects"][key] = value.clone();
        }
        registration["registry_generation"] = json!(42);
        let send = |w: &mut Worker, payload| {
            let request: ControlRequestEnvelope = serde_json::from_value(payload).unwrap();
            w.control(&encode_request(&request).unwrap())
        };
        assert!(matches!(
            send(&mut worker, registration),
            Output::Reply { .. }
        ));
        doc["registry_generation"] = json!(42);
        doc["spans"].as_array_mut().unwrap().truncate(1);
        doc["spans"][0]["span"]["context"] = json!({});
        doc["spans"][0]["span"]["text"] = json!("x");
        doc["actions"] = json!([]);
        let render = |w: &mut Worker| {
            let mut plan = w.timelines.ready.take().unwrap();
            let mut preview = plan.preview.take();
            plan.bind_voices(preview.as_deref_mut(), |engine, voice| {
                engine == "ios" && voice == "reed"
            })
            .unwrap();
            let token = CancellationToken::new();
            plan.prepare(&AudioFileLoader::new(), None, &token).unwrap();
            let mut dry = vec![0.1; 256];
            dry[32] = -0.15;
            let speech = plan.render(&dry, 44100, 1, &[], &token).unwrap();
            let tail = plan
                .tail
                .take()
                .map(|audio| audio.samples)
                .unwrap_or_default();
            if let Some(mut preview) = preview {
                preview.accepted();
                preview.started();
                let line = preview.finish(omnivox_tts::control::PreviewStatus::Completed, None);
                let result = decode_response(line.split_once(' ').unwrap().1).unwrap();
                let result = serde_json::to_value(result).unwrap();
                assert_eq!(result["realized"]["voice_id"], "reed");
                assert_eq!(result["degraded_effects"], json!([]));
                if result["type"] == "preview_voice_completed" {
                    assert_eq!(
                        result["realizations"],
                        json!([{"engine_id":"ios","voice_id":"reed"}])
                    );
                }
            }
            (speech.samples, tail)
        };
        worker.record(&layered_record(doc.clone(), "emacsvox_timeline"));
        let expected = render(&mut worker);
        assert!(expected.1.iter().any(|s| s.abs() > 0.001));
        doc["generation"] = json!(10);
        worker.record(&layered_record(doc, "emacsvox_letter"));
        assert_eq!(render(&mut worker), expected);

        let mut exact = json!({"protocol_version":1,"request_id":20,"type":"preview",
                               "text":"x","selector":selector});
        assert!(matches!(
            send(&mut worker, exact.clone()),
            Output::Preview { .. }
        ));
        let neutral = render(&mut worker);
        assert!(neutral.1.is_empty());
        assert_ne!(expected.0, neutral.0);
        exact["effects"] = effects.clone();
        assert!(matches!(send(&mut worker, exact), Output::Preview { .. }));
        assert_eq!(render(&mut worker), expected);

        let chain = json!({"protocol_version":1,"request_id":21,"type":"preview_voice",
            "text":"x","preferences":[{"kind":"exact","engine_id":"ios","voice_id":"missing"},selector],
            "effects":effects,"fallback_policy":{"preferred_engines":[],"fallback_engines":[],
            "allow_same_language_on_requested_engine":false,"global_default":null},"disabled_engine_ids":[]});
        assert!(matches!(send(&mut worker, chain), Output::Preview { .. }));
        assert_eq!(render(&mut worker), expected);
    }

    #[test]
    fn palette_letter_validates_before_interrupting_and_uses_character_settings() {
        let (mut w, mut doc) = layered_worker();
        w.record("tts_set_speech_rate 50");
        w.record("tts_set_character_scale 1.5");
        doc["spans"].as_array_mut().unwrap().truncate(1);
        let invalid = layered_record(doc.clone(), "emacsvox_letter");
        assert!(
            matches!(w.record(&invalid),Some(Output::Reply { line }) if line.ends_with(" failed"))
        );
        assert!(w.timelines.ready.is_none());
        doc["spans"][0]["span"]["text"] = json!("É");
        let record = layered_record(doc.clone(), "emacsvox_letter");
        assert!(matches!(
            w.record(&record),
            Some(Output::Timeline {
                interrupt: true,
                ..
            })
        ));
        let mut plan = w.timelines.ready.take().unwrap();
        plan.prepare(&AudioFileLoader::new(), None, &CancellationToken::new())
            .unwrap();
        let character = &plan.chunks[0].voice;
        assert_eq!(
            (character.text.as_str(), character.rate, character.pitch),
            ("é", 0.75, 1.5)
        );
        assert!(character.anchors.is_empty());
        assert!(
            matches!(w.record(&record),Some(Output::Reply{line}) if line.ends_with(" cancelled"))
        );
        doc["generation"] = json!(9);
        doc["registry_generation"] = json!(40);
        assert!(
            matches!(w.record(&layered_record(doc,"emacsvox_letter")),Some(Output::Reply{line}) if line.ends_with(" failed"))
        );
    }

    #[test]
    fn rich_tone_fixtures_match_desktop_stereo_samples_in_both_placements() {
        use omnivox_core::tone_command::parse_rich_presentation_tone_arguments;
        use omnivox_tts::{
            timeline_playback::prepare_shaped_tone_audio, timeline_v6::encode_timeline_v6,
        };
        let token = CancellationToken::new();
        for fixture in [
            include_str!("../../docs/protocol-fixtures/richer-tones.json"),
            include_str!("../../docs/protocol-fixtures/extended-tones.json"),
        ] {
            let fixture: serde_json::Value = serde_json::from_str(fixture).unwrap();
            for (mode, boost) in [("overlay", 0), ("insert", 0), ("overlay", 3), ("insert", 3)] {
                let (mut worker, _) = layered_worker();
                worker.record("tts_set_tone_volume 0.625");
                let mut doc = fixture["timeline"].clone();
                doc["registry_generation"] = json!(41);
                doc["actions"][0]["mode"] = json!(mode);
                let wire = encode_timeline_v6(&serde_json::from_value(doc.clone()).unwrap(), false)
                    .unwrap();
                let Output::Timeline { key: Some(key), .. } =
                    worker.record(&format!("emacsvox_timeline {wire}")).unwrap()
                else {
                    panic!("rich timeline rejected")
                };
                assert_eq!(key, format!("{}:navigation", doc["protocol_version"]));
                let mut plan = worker.timelines.ready.take().unwrap();
                plan.loudness.set(boost);
                plan.prepare(&AudioFileLoader::new(), None, &token).unwrap();
                let dry = vec![0.125; 2048];
                let speech = 0.125 * 10.0_f32.powf(f32::from(boost) / 20.0);
                let pcm = plan
                    .render(
                        &dry,
                        44100,
                        1,
                        &[AnchorFrame {
                            frame: 0,
                            precision: 0,
                        }],
                        &token,
                    )
                    .unwrap();
                let parameters =
                    parse_rich_presentation_tone_arguments(fixture["standalone"].as_str().unwrap())
                        .unwrap()
                        .tone;
                let mut unity = parameters;
                unity.volume = 1.0;
                let raw = prepare_shaped_tone_audio(&unity, &worker.state, &|| false).unwrap();
                let mut expected: Vec<_> =
                    raw.samples.iter().map(|x| *x * parameters.volume).collect();
                if mode == "insert" {
                    expected.extend(vec![speech; dry.len() * 2]);
                } else {
                    expected.resize(dry.len() * 2, 0.0);
                    expected.iter_mut().for_each(|v| *v += speech);
                }
                assert_eq!(pcm.samples.len(), expected.len());
                assert!(
                    pcm.samples == expected,
                    "wrong stereo samples in {mode} timeline {}",
                    doc["protocol_version"]
                );
                let marker = omnivox_tts::marker_protocol::decode_marker_event(
                    plan.events[0].line.split_once(' ').unwrap().1,
                )
                .unwrap();
                assert_eq!(marker.protocol_version, NATIVE_VOICE_EVENT_PROTOCOL_VERSION);
                let args = fixture["standalone"]
                    .as_str()
                    .unwrap()
                    .replace("overlay", mode);
                worker.record(&format!("emacsvox_tone {args}"));
                let Some(Output::Batch { items, .. }) = worker.record("d") else {
                    panic!("missing standalone tone")
                };
                let super::super::Item::Tone {
                    recipe: Some(json), ..
                } = &items[0]
                else {
                    panic!("missing tone shape")
                };
                let recipe: super::super::mix::ToneRecipe = serde_json::from_str(json).unwrap();
                let isolated = recipe.render(&token).unwrap();
                assert!(
                    isolated.samples
                        == prepare_shaped_tone_audio(&parameters, &worker.state, &|| false)
                            .unwrap()
                            .samples
                );
                let stopped = CancellationToken::new();
                stopped.cancel();
                assert!(recipe.render(&stopped).is_none());
            }
        }
    }

    #[test]
    fn multipart_timeout_and_stop_retire_one_owner_and_allow_fresh_work() {
        let mut worker = Worker::new();
        let old = parts(&envelope(1, 10));
        assert!(worker.record(&old[0]).is_none());
        worker.timelines.parts.as_mut().unwrap().0 = Instant::now();
        worker.timelines.expire();
        assert_eq!(
            worker.timelines.notices.pop_front().unwrap(),
            "__EMACSVOX_TRACKED__ 10 failed"
        );
        assert!(worker.record(&old[1]).is_none());
        let stopped = parts(&envelope(2, 20));
        worker.record(&stopped[0]);
        assert!(matches!(worker.record("s"), Some(Output::Stop)));
        assert_eq!(
            worker.timelines.notices.pop_front().unwrap(),
            "__EMACSVOX_TRACKED__ 20 cancelled"
        );
        let fresh = parts(&envelope(3, 30));
        worker.record(&fresh[0]);
        assert!(matches!(
            worker.record(&fresh[1]),
            Some(Output::Timeline { .. })
        ));
        worker.record(&fresh[0]);
        assert!(worker.record(&fresh[1]).is_none());
        assert_eq!(
            worker.timelines.notices.pop_front().unwrap(),
            "__EMACSVOX_TRACKED__ 30 cancelled"
        );
        assert!(worker.timelines.notices.is_empty());
    }

    #[test]
    fn bad_parts_do_not_capture_the_next_submission_or_unrelated_command() {
        let mut worker = Worker::new();
        let bad = parts(&envelope(7, 70));
        let fresh = parts(&envelope(8, 80));
        worker.record(&bad[0]);
        worker.record(&fresh[0]);
        assert!(matches!(
            worker.record(&fresh[1]),
            Some(Output::Timeline { .. })
        ));
        assert_eq!(
            worker.timelines.notices.pop_front().unwrap(),
            "__EMACSVOX_TRACKED__ 70 failed"
        );
        let unclosed = parts(&envelope(9, 90));
        worker.record(&unclosed[0]);
        worker.record("q fresh");
        assert!(matches!(worker.record("d"), Some(Output::Batch { .. })));
        assert_eq!(
            worker.timelines.notices.pop_front().unwrap(),
            "__EMACSVOX_TRACKED__ 90 failed"
        );
        assert!(worker.timelines.notices.is_empty());
    }
}
