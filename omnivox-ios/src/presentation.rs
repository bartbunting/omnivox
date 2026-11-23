//! Admit Emacs presentations on the wire and render Apple speech on the desktop sample clock.
use super::{apply_style, mix::canonical_voice, Output, Receipts, Worker, ENGINE};
use omnivox_audio::{
    AudioBuffer, AudioFileLoader, CancellationToken, PostSynthesisProcessor, TimelineAudioRenderer,
};
use omnivox_core::{
    text::CapitalizationTone,
    timeline::{ResolvedTimelineAction, ScheduledTimeline},
    TtsState,
};
use omnivox_tts::{
    contracts::{AcssCapabilities, AcssDimension, PhysicalVoiceId, PostSynthesisStyle},
    marker_protocol::{format_marker_event, MarkerEvent, MarkerEventEnvelope},
    timeline_plan::validate_presentation_timeline_action_windows,
    timeline_playback::{
        build_speech_output_pipeline, post_synthesis_parameters, prepare_speech_timeline_actions,
        prepare_timeline_resources_with_loader, prepare_timeline_spans, speech_trimmer,
        PreparedTimelineStyle, TimelineChunkAction, MAX_PRESENTATION_DECODED_PCM_SAMPLES,
    },
    timeline_protocol::{
        PresentationDeliveryPolicy, PresentationEffectDirective, PresentationTimelineEnvelope,
    },
    timeline_v4::TimelineDocument,
    transaction::{
        MultipartTimelineAssembler, PreparedStructuredPresentation, PresentationGenerations,
        StructuredTimelineRejectionKind,
    },
    AnchorAffinity, AnchorResolution,
};
use serde::Serialize;
use std::{
    collections::VecDeque,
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

type VoiceSettings = (Option<String>, f32, f32, f32);
impl Worker {
    pub(super) fn timeline_record(&mut self, arg: &str, part: bool) -> Option<Output> {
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
        let TimelineDocument::Legacy(document) = prepared.timeline else {
            return Some(Output::Reply {
                line: receipts.failed,
            });
        };
        if validate_presentation_timeline_action_windows(&document, &self.state).is_err() {
            return Some(Output::Reply {
                line: receipts.failed,
            });
        }
        self.timelines.generations.commit(prepared.generation);
        let voices = document
            .spans
            .iter()
            .map(|span| {
                let (id, rate, pitch, gain) =
                    self.logical_settings(span.logical_voice_id.as_deref());
                let selected = self
                    .engine
                    .voice(&id)
                    .map(|v| v.id.voice_id)
                    .or_else(|| self.engine.default_voice_id.clone());
                // The desktop output pipeline applies host volume after trimming.
                let voice_gain = if self.state.voice_volume > 0.0 {
                    gain / self.state.voice_volume
                } else {
                    1.0
                };
                (selected, rate, pitch, voice_gain)
            })
            .collect();
        let key = (document.effective_delivery_policy() == PresentationDeliveryPolicy::Replaceable)
            .then(|| {
                format!(
                    "{}:{}",
                    document.protocol_version,
                    document.replacement_key.as_deref().unwrap_or("")
                )
            });
        // Bound admitted decoded documents even if transported as many small records.
        let bytes = serde_json::to_vec(&document).ok()?.len();
        self.timelines.ready = Some(Box::new(Presentation {
            dispatch_id: document.dispatch_id,
            document: Some(document),
            state: self.state.clone(),
            capabilities: self.engine.capabilities.acss,
            voices,
            chunks: Vec::new(),
            next: 0,
            sequence: 0,
            renderer: Default::default(),
            effects: PostSynthesisProcessor::new(),
            events: Vec::new(),
            tail: None,
        }));
        Some(Output::Timeline {
            key,
            bytes,
            receipts,
        })
    }
}

#[derive(Serialize)]
struct Anchor {
    offset: u32,
    after: bool,
}
#[derive(Serialize)]
struct VoiceChunk {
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
    caps: Vec<CapitalizationTone>,
    actions: Vec<TimelineChunkAction>,
    style: PostSynthesisStyle,
    reset_effects: bool,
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
    dispatch_id: u64,
    document: Option<PresentationTimelineEnvelope>,
    state: TtsState,
    capabilities: AcssCapabilities,
    voices: Vec<VoiceSettings>,
    chunks: Vec<Chunk>,
    next: usize,
    sequence: u64,
    renderer: TimelineAudioRenderer,
    effects: PostSynthesisProcessor,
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
        let cancelled = || token.is_cancelled();
        let resources = prepare_timeline_resources_with_loader(
            &document.actions,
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
        let spans = prepare_timeline_spans(&document, &self.state, &resources, &cancelled).ok()?;
        let mut style = PostSynthesisStyle::default();
        for (span, (voice, mut rate, mut pitch, mut gain)) in
            spans.into_iter().zip(self.voices.drain(..))
        {
            let PreparedTimelineStyle::Legacy { acss, effects } = span.style else {
                return None;
            };
            let applied = acss.degrade_for(&self.capabilities);
            apply_style(&applied.style, &mut rate, &mut pitch, &mut gain);
            let mut reset = !matches!(effects, PresentationEffectDirective::Retain);
            match effects {
                PresentationEffectDirective::Replace { style: v, .. } => style = v,
                PresentationEffectDirective::End => style = Default::default(),
                PresentationEffectDirective::Retain => {}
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
                        kind: "speech",
                        text: words.text,
                        voice: voice.clone(),
                        rate: rate.clamp(0.0, 2.0),
                        pitch: pitch.clamp(0.5, 2.0),
                        gain: gain.clamp(0.0, 1.0),
                        anchors,
                    },
                    logical_voice: span.logical_voice_id.clone(),
                    degraded: applied.omitted.clone(),
                    actions,
                    caps: words.capitalization_tones,
                    style: style.clone(),
                    reset_effects: std::mem::take(&mut reset),
                });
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
        let (actions, resources) = prepare_speech_timeline_actions(
            &chunk.caps,
            &chunk.actions,
            &chunk.style,
            &self.state,
            &cancelled,
        )
        .ok()?;
        if chunk.reset_effects {
            self.effects = PostSynthesisProcessor::new();
        }
        let styled =
            self.effects
                .process_window(&dry, post_synthesis_parameters(&chunk.style), last);
        let frames = styled.audio.frame_count() as u64;
        let uid = self.next as u64 + 1;
        let started = |frame_count| MarkerEvent::UtteranceStarted {
            utterance_id: uid,
            text: chunk.voice.text.clone(),
            engine_id: ENGINE.into(),
            actual_voice: chunk
                .voice
                .voice
                .as_ref()
                .map(|id| PhysicalVoiceId::new(ENGINE, id)),
            logical_voice_id: chunk.logical_voice.clone(),
            sample_rate: 44100,
            frame_count,
        };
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
        let rendered = self
            .renderer
            .render_shared_window(&styled.audio, &scheduled, &resources, last)
            .ok()?;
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
        let reached =
            std::iter::once((0, started(rendered.audio.frame_count() as u64))).chain(markers);
        for (frame, event) in reached {
            self.sequence += 1;
            self.events.push(PlayedEvent {
                frame,
                line: format_marker_event(&MarkerEventEnvelope {
                    protocol_version: 2,
                    dispatch_id: self.dispatch_id,
                    sequence: self.sequence,
                    event,
                })
                .ok()?,
            });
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
    use omnivox_tts::timeline_protocol::encode_presentation_timeline;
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
