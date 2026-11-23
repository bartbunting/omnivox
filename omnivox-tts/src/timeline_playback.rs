//! Prepare bounded timeline resources and per-span playback actions before synthesis.
use crate::{
    contracts::{apply_rate_offset, NormalizedAcss, PostSynthesisStyle},
    timeline_plan::{
        index_timeline_actions, prepare_timeline_text_layout, validate_timeline_span_layout,
        PreparedTimelineSpanLayout,
    },
    timeline_protocol::{
        PresentationAction, PresentationAudioMode, PresentationEffectBus,
        PresentationEffectDirective, PresentationSpeechSpan, PresentationTimelineAction,
        PresentationTimelineEnvelope,
    },
    AnchorAffinity,
};
use omnivox_audio::SilenceTrimmer;
use omnivox_audio::{
    buffer::{CHANNELS, SAMPLE_RATE},
    AudioBuffer, AudioFileLoader, AudioPipeline, ChannelRouter, PostSynthesisParameters,
    PostSynthesisProcessor, SharedPreparedAudioResource, ToneGenerator, VolumeAdjust,
    MAX_AUDIO_CACHE_SAMPLES, MAX_EFFECT_TAIL_FRAMES,
};
use omnivox_core::{
    text::{rate_scaled_padding, CapitalizationTone, PreparedSpeechChunk},
    timeline::{
        ActionAffinity, AudioActionMode, EffectBus, PresentationPosition, TimelineAction,
        TimelineActionId, TimelineActionKind,
    },
    tone::{ToneParameters, ToneShape},
    ChannelMode, TtsState,
};
use std::collections::{HashMap, HashSet};
use std::{fmt, sync::Arc};

pub fn build_tone_pipeline(state: &TtsState) -> AudioPipeline {
    let mut pipeline = AudioPipeline::new();
    pipeline.push(Box::new(VolumeAdjust::new(state.tone_volume)));
    pipeline.push(Box::new(ChannelRouter::new(
        state.tone_routing.channel_mode,
    )));
    pipeline
}

pub fn build_sound_pipeline(state: &TtsState) -> AudioPipeline {
    let mut pipeline = AudioPipeline::new();
    pipeline.push(Box::new(VolumeAdjust::new(state.sound_volume)));
    pipeline.push(Box::new(ChannelRouter::new(
        state.sound_routing.channel_mode,
    )));
    pipeline
}

pub fn check_audio_preparation_cancelled(
    cancelled: &dyn Fn() -> bool,
) -> Result<(), omnivox_audio::AudioError> {
    if cancelled() {
        Err(omnivox_audio::AudioError::Cancelled)
    } else {
        Ok(())
    }
}

pub fn prepare_shaped_tone_audio(
    tone: &ToneParameters,
    state: &TtsState,
    cancelled: &dyn Fn() -> bool,
) -> Result<AudioBuffer, omnivox_audio::AudioError> {
    let mut audio = ToneGenerator::generate_shaped(tone, cancelled)?;
    build_tone_pipeline(state).process(&mut audio)?;
    check_audio_preparation_cancelled(cancelled)?;
    Ok(audio)
}

#[derive(Debug, Clone)]
pub struct TimelineChunkAction {
    pub id: String,
    pub text_offset: u32,
    pub affinity: AnchorAffinity,
    pub kind: TimelineChunkActionKind,
}

#[derive(Debug, Clone)]
pub enum TimelineChunkActionKind {
    Audio {
        resource: TimelineAudioResource,
        mode: AudioActionMode,
        volume: f32,
        effect_bus: EffectBus,
    },
    SemanticEvent,
}

#[derive(Debug, Clone)]
pub enum TimelineAudioResource {
    File {
        audio: Arc<AudioBuffer>,
        pan: f32,
    },
    Tone {
        frequency_hz: f32,
        duration_ms: u32,
        pan: f32,
        shape: ToneShape,
    },
    Silence {
        duration_ms: u32,
    },
}

pub const MAX_PRESENTATION_DECODED_PCM_SAMPLES: usize = MAX_AUDIO_CACHE_SAMPLES;

#[derive(Debug, PartialEq, Eq)]
pub enum TimelinePreparationError {
    Cancelled,
    Invalid(String),
}

impl fmt::Display for TimelinePreparationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => formatter.write_str("structured presentation preparation cancelled"),
            Self::Invalid(message) => formatter.write_str(message),
        }
    }
}

struct PresentationPcmBudget {
    limit: usize,
    retained: usize,
    shared_allocations: HashSet<usize>,
}

impl PresentationPcmBudget {
    fn new(limit: usize) -> Self {
        Self {
            limit,
            retained: 0,
            shared_allocations: HashSet::new(),
        }
    }

    fn retain_shared(
        &mut self,
        action_id: &str,
        audio: &Arc<AudioBuffer>,
    ) -> Result<(), TimelinePreparationError> {
        let allocation = Arc::as_ptr(audio) as usize;
        if self.shared_allocations.contains(&allocation) {
            return Ok(());
        }
        self.reserve(action_id, audio.samples.len())?;
        self.shared_allocations.insert(allocation);
        Ok(())
    }

    fn retain_private(
        &mut self,
        action_id: &str,
        samples: usize,
    ) -> Result<(), TimelinePreparationError> {
        self.reserve(action_id, samples)
    }

    fn reserve(&mut self, action_id: &str, samples: usize) -> Result<(), TimelinePreparationError> {
        let attempted = self.retained.saturating_add(samples);
        if attempted > self.limit {
            return Err(TimelinePreparationError::Invalid(format!(
                "action {action_id} would retain {attempted} decoded PCM samples; presentation maximum is {}",
                self.limit
            )));
        }
        self.retained = attempted;
        Ok(())
    }
}

pub fn check_timeline_preparation_cancelled(
    cancelled: &dyn Fn() -> bool,
) -> Result<(), TimelinePreparationError> {
    if cancelled() {
        Err(TimelinePreparationError::Cancelled)
    } else {
        Ok(())
    }
}

impl TimelineAudioResource {
    pub fn materialize(
        &self,
        state: &TtsState,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Arc<AudioBuffer>, omnivox_audio::AudioError> {
        check_audio_preparation_cancelled(cancelled)?;
        let prepared = match self {
            Self::File { audio, pan } => {
                if state.sound_volume == 1.0
                    && state.sound_routing.channel_mode == ChannelMode::Both
                    && *pan == 0.5
                {
                    return Ok(Arc::clone(audio));
                }
                let mut prepared = (**audio).clone();
                build_sound_pipeline(state).process(&mut prepared)?;
                apply_action_pan(&mut prepared, *pan);
                Ok(Arc::new(prepared))
            }
            Self::Tone {
                frequency_hz,
                duration_ms,
                pan,
                shape,
            } => {
                // Timeline scheduling applies action gain after effects. Keep
                // generation at unity so the cue gain is applied exactly once.
                let mut audio = prepare_shaped_tone_audio(
                    &ToneParameters {
                        frequency_hz: *frequency_hz,
                        duration_ms: *duration_ms,
                        volume: 1.0,
                        shape: *shape,
                    },
                    state,
                    cancelled,
                )?;
                apply_action_pan(&mut audio, *pan);
                Ok(Arc::new(audio))
            }
            Self::Silence { duration_ms } => {
                Ok(Arc::new(AudioBuffer::silence(*duration_ms as f32 / 1000.0)))
            }
        }?;
        check_audio_preparation_cancelled(cancelled)?;
        Ok(prepared)
    }
}

pub fn canonical_samples_for_duration_ms(duration_ms: u32) -> usize {
    (SAMPLE_RATE as usize)
        .saturating_mul(duration_ms as usize)
        .saturating_div(1000)
        .saturating_mul(CHANNELS as usize)
}

fn effect_tail_samples(effect_bus: PresentationEffectBus) -> usize {
    if effect_bus == PresentationEffectBus::Speech {
        MAX_EFFECT_TAIL_FRAMES.saturating_mul(CHANNELS as usize)
    } else {
        0
    }
}

#[derive(Debug)]
pub struct PreparedTimelineSpan {
    pub id: u64,
    pub logical_voice_id: Option<String>,
    pub style: PreparedTimelineStyle,
    pub chunks: Vec<PreparedSpeechChunk>,
    pub actions: Vec<Vec<TimelineChunkAction>>,
}

#[derive(Debug)]
pub enum PreparedTimelineStyle {
    EngineLayered {
        context: crate::voice_choices::VoiceStylePatch,
        placement: crate::voice_preview_v2::VoicePlacement,
    },
    Legacy {
        acss: NormalizedAcss,
        effects: PresentationEffectDirective,
    },
    Layered {
        context: crate::voice_choices::VoiceStylePatch,
        placement: crate::voice_preview_v2::VoicePlacement,
    },
}

impl PreparedTimelineStyle {
    /// Carry an explicit effect scope through adjacent legacy spans. A
    /// layered span owns its style and starts the next legacy run neutral.
    pub fn update_legacy_effects(&self, active: &mut Option<PostSynthesisStyle>) {
        match self {
            Self::Legacy {
                effects: PresentationEffectDirective::Retain,
                ..
            } => {}
            Self::Legacy {
                effects: PresentationEffectDirective::Replace { style, .. },
                ..
            } => {
                *active = Some(style.clone());
            }
            _ => *active = Some(PostSynthesisStyle::default()),
        }
    }
}

pub fn apply_tone_shapes(
    resources: &mut HashMap<String, TimelineAudioResource>,
    shapes: &HashMap<String, ToneShape>,
) -> Result<(), TimelinePreparationError> {
    for (id, shape) in shapes {
        match resources.get_mut(id) {
            Some(TimelineAudioResource::Tone { shape: target, .. }) => *target = *shape,
            _ => {
                return Err(TimelinePreparationError::Invalid(format!(
                    "shape {id} has no tone resource"
                )))
            }
        }
    }
    Ok(())
}

pub fn prepare_timeline_resources(
    actions: &[PresentationTimelineAction],
    state: &TtsState,
    loader: &AudioFileLoader,
    cancelled: &dyn Fn() -> bool,
) -> Result<HashMap<String, TimelineAudioResource>, TimelinePreparationError> {
    prepare_timeline_resources_with_sample_limit(
        actions,
        state,
        loader,
        MAX_PRESENTATION_DECODED_PCM_SAMPLES,
        cancelled,
    )
}

pub fn prepare_timeline_resources_with_sample_limit(
    actions: &[PresentationTimelineAction],
    state: &TtsState,
    loader: &AudioFileLoader,
    sample_limit: usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<HashMap<String, TimelineAudioResource>, TimelinePreparationError> {
    prepare_timeline_resources_with_loader(actions, state, sample_limit, cancelled, &|path| {
        loader.load_shared(path)
    })
}

/// Resolve each named resource through the platform's allowed icon roots.
pub fn prepare_timeline_resources_with_loader(
    actions: &[PresentationTimelineAction],
    state: &TtsState,
    sample_limit: usize,
    cancelled: &dyn Fn() -> bool,
    load: &dyn Fn(&std::path::Path) -> Result<Arc<AudioBuffer>, omnivox_audio::AudioError>,
) -> Result<HashMap<String, TimelineAudioResource>, TimelinePreparationError> {
    let mut resources = HashMap::new();
    let mut budget = PresentationPcmBudget::new(sample_limit);
    for action in actions {
        check_timeline_preparation_cancelled(cancelled)?;
        let resource = match &action.action {
            PresentationAction::Audio {
                path,
                pan,
                effect_bus,
                ..
            } => {
                let audio = load(std::path::Path::new(path)).map_err(|error| {
                    TimelinePreparationError::Invalid(format!("action {}: {error}", action.id))
                })?;
                check_timeline_preparation_cancelled(cancelled)?;
                budget.retain_shared(&action.id, &audio)?;
                if state.sound_volume != 1.0
                    || state.sound_routing.channel_mode != ChannelMode::Both
                    || *pan != 0.5
                    || *effect_bus == PresentationEffectBus::Speech
                {
                    budget.retain_private(
                        &action.id,
                        audio
                            .samples
                            .len()
                            .saturating_add(effect_tail_samples(*effect_bus)),
                    )?;
                }
                if audio.is_empty() {
                    return Err(TimelinePreparationError::Invalid(format!(
                        "action {} decoded to empty audio",
                        action.id
                    )));
                }
                TimelineAudioResource::File { audio, pan: *pan }
            }
            PresentationAction::Tone {
                frequency_hz,
                duration_ms,
                pan,
                effect_bus,
                ..
            } => {
                budget.retain_private(
                    &action.id,
                    canonical_samples_for_duration_ms(*duration_ms)
                        .saturating_add(effect_tail_samples(*effect_bus)),
                )?;
                TimelineAudioResource::Tone {
                    frequency_hz: *frequency_hz,
                    duration_ms: *duration_ms,
                    pan: *pan,
                    shape: ToneShape::default(),
                }
            }
            PresentationAction::Silence { duration_ms } => {
                budget
                    .retain_private(&action.id, canonical_samples_for_duration_ms(*duration_ms))?;
                TimelineAudioResource::Silence {
                    duration_ms: *duration_ms,
                }
            }
            PresentationAction::SemanticEvent => continue,
        };
        resources.insert(action.id.clone(), resource);
    }
    Ok(resources)
}

pub fn apply_action_pan(audio: &mut AudioBuffer, normalized_pan: f32) {
    let pan = normalized_pan.clamp(0.0, 1.0) * 2.0 - 1.0;
    for frame in audio.samples.chunks_exact_mut(2) {
        if pan < 0.0 {
            frame[1] *= 1.0 + pan;
        } else {
            frame[0] *= 1.0 - pan;
        }
    }
}

pub fn prepare_timeline_spans(
    timeline: &PresentationTimelineEnvelope,
    state: &TtsState,
    resources: &HashMap<String, TimelineAudioResource>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<PreparedTimelineSpan>, TimelinePreparationError> {
    check_timeline_preparation_cancelled(cancelled)?;
    let actions_by_span = index_timeline_actions(&timeline.actions);
    check_timeline_preparation_cancelled(cancelled)?;
    let mut spans = Vec::with_capacity(timeline.spans.len());
    for span in &timeline.spans {
        check_timeline_preparation_cancelled(cancelled)?;
        spans.push(prepare_timeline_span(
            span,
            actions_by_span.get(&span.id).map_or(&[], Vec::as_slice),
            state,
            resources,
            cancelled,
        )?);
    }
    Ok(spans)
}

/// Prepare each validated legacy or layered span on the same speech and action windows.
pub fn prepare_mixed_timeline_spans(
    timeline: &crate::timeline_v4::PresentationTimelineV4,
    state: &TtsState,
    resources: &HashMap<String, TimelineAudioResource>,
    letter: Option<&str>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<PreparedTimelineSpan>, TimelinePreparationError> {
    use crate::timeline_v4::MixedSpeechSpan;
    let actions = index_timeline_actions(&timeline.actions);
    let mut spans = Vec::with_capacity(timeline.spans.len());
    for span in &timeline.spans {
        check_timeline_preparation_cancelled(cancelled)?;
        let span_actions = actions.get(&span.id()).map_or(&[][..], Vec::as_slice);
        let mut prepared = match span {
            MixedSpeechSpan::Legacy(span) => {
                prepare_timeline_span(span, span_actions, state, resources, cancelled)?
            }
            MixedSpeechSpan::EngineLayered(span) => prepare_timeline_span_data(
                span.id,
                &span.text,
                Some(span.logical_voice_id.clone()),
                PreparedTimelineStyle::EngineLayered {
                    context: span.context.clone(),
                    placement: span.placement.clone(),
                },
                span_actions,
                state,
                resources,
                cancelled,
            )?,
            MixedSpeechSpan::Layered(span) => prepare_timeline_span_data(
                span.id,
                &span.text,
                Some(span.logical_voice_id.clone()),
                PreparedTimelineStyle::Layered {
                    context: span.context.clone(),
                    placement: span.placement.clone(),
                },
                span_actions,
                state,
                resources,
                cancelled,
            )?,
        };
        if let Some(text) = letter {
            // Isolated characters bypass punctuation, word splitting and
            // prose capitalization. The caller applies the character rate and pitch.
            prepared.chunks = vec![PreparedSpeechChunk {
                text: text.to_owned(),
                capitalization_tones: Vec::new(),
                source_start: 0,
                source_end: text.len() as u32,
            }];
            prepared.actions = vec![Vec::new()];
        }
        for chunk in &prepared.chunks {
            crate::marker_protocol::preflight_v3_utterance_text(timeline.dispatch_id, &chunk.text)
                .map_err(|error| TimelinePreparationError::Invalid(error.to_string()))?;
        }
        spans.push(prepared);
    }
    Ok(spans)
}

pub fn prepare_timeline_span(
    span: &PresentationSpeechSpan,
    span_actions: &[&PresentationTimelineAction],
    state: &TtsState,
    resources: &HashMap<String, TimelineAudioResource>,
    cancelled: &dyn Fn() -> bool,
) -> Result<PreparedTimelineSpan, TimelinePreparationError> {
    check_timeline_preparation_cancelled(cancelled)?;
    let mut acss = span.acss.clone();
    if let Some(rate_offset) = span.rate_offset.filter(|offset| *offset != 0) {
        acss.rate = Some(apply_rate_offset(state.speech_rate, rate_offset));
    }
    check_timeline_preparation_cancelled(cancelled)?;
    prepare_timeline_span_data(
        span.id,
        &span.text,
        span.logical_voice_id.clone(),
        PreparedTimelineStyle::Legacy {
            acss,
            effects: span.effects.clone(),
        },
        span_actions,
        state,
        resources,
        cancelled,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn prepare_timeline_span_data(
    id: u64,
    text: &str,
    logical_voice_id: Option<String>,
    style: PreparedTimelineStyle,
    span_actions: &[&PresentationTimelineAction],
    state: &TtsState,
    resources: &HashMap<String, TimelineAudioResource>,
    cancelled: &dyn Fn() -> bool,
) -> Result<PreparedTimelineSpan, TimelinePreparationError> {
    let layout = prepare_timeline_text_layout(id, text, span_actions, state);
    check_timeline_preparation_cancelled(cancelled)?;
    validate_timeline_span_layout(id, &layout).map_err(TimelinePreparationError::Invalid)?;
    let PreparedTimelineSpanLayout {
        chunks,
        action_positions,
    } = layout;
    let mut actions_by_chunk = vec![Vec::new(); chunks.len()];
    for (action, position) in span_actions.iter().copied().zip(action_positions) {
        check_timeline_preparation_cancelled(cancelled)?;
        let kind = match &action.action {
            PresentationAction::Audio {
                mode,
                volume,
                effect_bus,
                ..
            }
            | PresentationAction::Tone {
                mode,
                volume,
                effect_bus,
                ..
            } => TimelineChunkActionKind::Audio {
                resource: resources.get(&action.id).cloned().ok_or_else(|| {
                    TimelinePreparationError::Invalid(format!(
                        "action {} has no prepared resource",
                        action.id
                    ))
                })?,
                mode: convert_audio_mode(*mode),
                volume: *volume,
                effect_bus: convert_effect_bus(*effect_bus),
            },
            PresentationAction::Silence { .. } => TimelineChunkActionKind::Audio {
                resource: resources.get(&action.id).cloned().ok_or_else(|| {
                    TimelinePreparationError::Invalid(format!(
                        "action {} has no prepared silence",
                        action.id
                    ))
                })?,
                mode: AudioActionMode::Insert,
                volume: 1.0,
                effect_bus: EffectBus::Dry,
            },
            PresentationAction::SemanticEvent => TimelineChunkActionKind::SemanticEvent,
        };
        actions_by_chunk[position.chunk_index].push(TimelineChunkAction {
            id: action.id.clone(),
            text_offset: position.local_offset,
            affinity: position.affinity,
            kind,
        });
    }
    Ok(PreparedTimelineSpan {
        id,
        logical_voice_id,
        style,
        chunks,
        actions: actions_by_chunk,
    })
}

fn convert_audio_mode(mode: PresentationAudioMode) -> AudioActionMode {
    match mode {
        PresentationAudioMode::Insert => AudioActionMode::Insert,
        PresentationAudioMode::Overlay => AudioActionMode::Overlay,
    }
}

fn convert_effect_bus(bus: PresentationEffectBus) -> EffectBus {
    match bus {
        PresentationEffectBus::Dry => EffectBus::Dry,
        PresentationEffectBus::Speech => EffectBus::Speech,
    }
}

pub fn prepare_tone_audio(
    frequency_hz: f32,
    duration_ms: u32,
    state: &TtsState,
    cancelled: &dyn Fn() -> bool,
) -> Result<AudioBuffer, omnivox_audio::AudioError> {
    let mut audio =
        ToneGenerator::generate_interruptible(frequency_hz, duration_ms, 1.0, cancelled)?;
    build_tone_pipeline(state).process(&mut audio)?;
    check_audio_preparation_cancelled(cancelled)?;
    Ok(audio)
}

pub fn post_synthesis_parameters(style: &PostSynthesisStyle) -> PostSynthesisParameters {
    let style = style.clone().clamped();
    let logarithmic =
        |minimum: f32, maximum: f32, value: f32| minimum * (maximum / minimum).powf(value);
    PostSynthesisParameters {
        gain: style
            .gain
            .map(|value| 10.0_f32.powf(((value - 0.5) * 24.0) / 20.0))
            .unwrap_or(1.0),
        low_pass_hz: style
            .low_pass
            .map(|value| logarithmic(200.0, 20_000.0, value)),
        high_pass_hz: style
            .high_pass
            .map(|value| logarithmic(20.0, 3_000.0, value)),
        pan: style.pan.map(|value| value * 2.0 - 1.0).unwrap_or(0.0),
        chorus: style.chorus.unwrap_or(0.0),
        reverb: style.reverb.unwrap_or(0.0),
        echo: style.echo.unwrap_or(0.0),
    }
}

pub fn prepare_speech_timeline_actions(
    tones: &[CapitalizationTone],
    timeline_actions: &[TimelineChunkAction],
    effects: &PostSynthesisStyle,
    state: &TtsState,
    cancelled: &dyn Fn() -> bool,
) -> Result<(Vec<TimelineAction>, Vec<SharedPreparedAudioResource>), omnivox_audio::AudioError> {
    check_audio_preparation_cancelled(cancelled)?;
    let mut actions = Vec::with_capacity(tones.len() + timeline_actions.len());
    let mut resources = Vec::with_capacity(tones.len() + timeline_actions.len());
    for tone in tones {
        let id = TimelineActionId::new(tone.id.clone())
            .map_err(|error| omnivox_audio::AudioError::TimelineError(error.to_string()))?;
        let audio = prepare_tone_audio(tone.frequency_hz, tone.duration_ms, state, cancelled)?;
        let action = TimelineAction {
            id: id.clone(),
            position: PresentationPosition::TextOffset {
                span_id: 0,
                utf8_offset: tone.text_offset,
                affinity: ActionAffinity::Before,
            },
            kind: TimelineActionKind::Audio {
                mode: AudioActionMode::Overlay,
                duration_frames: audio.frame_count() as u64,
                volume: 1.0,
                effect_bus: EffectBus::Dry,
            },
        };
        actions.push(action);
        resources.push(SharedPreparedAudioResource::new(id, Arc::new(audio)));
    }
    for action in timeline_actions {
        check_audio_preparation_cancelled(cancelled)?;
        let id = TimelineActionId::new(action.id.clone())
            .map_err(|error| omnivox_audio::AudioError::TimelineError(error.to_string()))?;
        let kind = match &action.kind {
            TimelineChunkActionKind::Audio {
                resource,
                mode,
                volume,
                effect_bus,
            } => {
                let mut audio = resource.materialize(state, cancelled)?;
                if audio.is_empty() {
                    return Err(omnivox_audio::AudioError::TimelineError(format!(
                        "action {} materialized to empty audio",
                        action.id
                    )));
                }
                if *effect_bus == EffectBus::Speech {
                    let mut processor = PostSynthesisProcessor::new();
                    let processed =
                        processor.process_window(&audio, post_synthesis_parameters(effects), true);
                    let mut processed_audio = processed.audio;
                    if let Some(tail) = processed.tail {
                        processed_audio.append(&tail);
                    }
                    audio = Arc::new(processed_audio);
                }
                let duration_frames = audio.frame_count() as u64;
                resources.push(SharedPreparedAudioResource::new(id.clone(), audio));
                TimelineActionKind::Audio {
                    mode: *mode,
                    duration_frames,
                    volume: *volume,
                    effect_bus: *effect_bus,
                }
            }
            TimelineChunkActionKind::SemanticEvent => TimelineActionKind::SemanticEvent,
        };
        actions.push(TimelineAction {
            id,
            position: PresentationPosition::TextOffset {
                span_id: 0,
                utf8_offset: action.text_offset,
                affinity: match action.affinity {
                    AnchorAffinity::Before => ActionAffinity::Before,
                    AnchorAffinity::After => ActionAffinity::After,
                },
            },
            kind,
        });
    }
    check_audio_preparation_cancelled(cancelled)?;
    Ok((actions, resources))
}

pub fn speech_trimmer(state: &TtsState, is_last: bool) -> SilenceTrimmer {
    let trailing = if is_last {
        rate_scaled_padding(state.speech_rate)
    } else {
        0.0
    };

    SilenceTrimmer::with_asymmetric_padding(0.01, 0.0, trailing)
}

pub fn build_speech_output_pipeline(state: &TtsState) -> AudioPipeline {
    let mut pipeline = AudioPipeline::new();
    pipeline.push(Box::new(VolumeAdjust::new(state.voice_volume)));
    pipeline.push(Box::new(ChannelRouter::new(
        state.speech_routing.channel_mode,
    )));
    pipeline
}
