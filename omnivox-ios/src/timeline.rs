//! Project the audible part of a local timing sample from the desktop playback plan.

use super::{apply_style, Item, Placement, Worker};
use omnivox_audio::AudioFileLoader;
use omnivox_core::timeline::{AudioActionMode, EffectBus};
use omnivox_tts::timeline_plan::validate_presentation_timeline_action_windows;
use omnivox_tts::timeline_playback::{
    prepare_timeline_resources, prepare_timeline_spans, PreparedTimelineStyle,
    TimelineAudioResource, TimelineChunkActionKind,
};
use omnivox_tts::timeline_protocol::PresentationEffectDirective;
use omnivox_tts::timeline_v4::TimelineDocument;
use omnivox_tts::transaction::PresentationGenerations;
use serde::Serialize;

#[derive(Serialize)]
pub(super) struct PositionedTone {
    offset: u32,
    after: bool,
    placement: Placement,
    hz: f32,
    ms: u32,
    gain: f32,
}

impl Worker {
    // A local audition has no Emacs dispatch owner or playback-event subscriber.
    // Its generation must never supersede an incoming presentation on this lane.
    pub(super) fn timing_sample(&self, payload: &str) -> Option<Vec<Item>> {
        let admission = PresentationGenerations::default()
            .prepare_timeline(payload)
            .ok()?;
        let TimelineDocument::Legacy(timeline) = admission.timeline else {
            return None;
        };
        validate_presentation_timeline_action_windows(&timeline, &self.state).ok()?;
        let loader = AudioFileLoader::with_remote_icons(None).ok()?;
        let resources =
            prepare_timeline_resources(&timeline.actions, &self.state, &loader, &|| false).ok()?;
        let spans = prepare_timeline_spans(&timeline, &self.state, &resources, &|| false).ok()?;
        let mut items = Vec::new();
        for span in spans {
            let PreparedTimelineStyle::Legacy { acss, effects } = span.style else {
                return None;
            };
            if matches!(effects, PresentationEffectDirective::Replace { .. }) {
                return None;
            }
            let (voice, mut rate, mut pitch, mut gain) =
                self.logical_settings(span.logical_voice_id.as_deref());
            apply_style(&acss, &mut rate, &mut pitch, &mut gain);
            for (words, actions) in span.chunks.into_iter().zip(span.actions) {
                let mut item = self.speech(words.text, &voice, rate, pitch, gain);
                let Item::Speech { marks, .. } = &mut item else {
                    return None;
                };
                for action in actions {
                    match action.kind {
                        TimelineChunkActionKind::SemanticEvent => {}
                        TimelineChunkActionKind::Audio {
                            resource:
                                TimelineAudioResource::Tone {
                                    frequency_hz,
                                    duration_ms,
                                    pan: 0.5,
                                    ..
                                },
                            mode,
                            volume,
                            effect_bus: EffectBus::Dry,
                        } => marks.push(PositionedTone {
                            offset: action.text_offset,
                            after: action.affinity == omnivox_tts::AnchorAffinity::After,
                            placement: match mode {
                                AudioActionMode::Insert => Placement::Insert,
                                AudioActionMode::Overlay => Placement::Overlay,
                            },
                            hz: frequency_hz,
                            ms: duration_ms,
                            gain: volume * self.state.tone_volume,
                        }),
                        _ => return None,
                    }
                }
                items.push(item);
            }
        }
        Some(items)
    }
}
