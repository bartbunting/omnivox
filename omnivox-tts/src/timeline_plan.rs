//! Prepare desktop and mobile speech windows from the same validated positions.
use crate::timeline_protocol::{
    PresentationAffinity, PresentationSpeechSpan, PresentationTimelineAction,
    PresentationTimelineEnvelope, PresentationTimelinePosition,
    MAX_TIMELINE_ACTIONS_PER_SPEECH_WINDOW,
};
use crate::{AnchorAffinity, MAX_SYNTHESIS_ANCHORS};
use omnivox_audio::MAX_TIMELINE_ACTIONS_PER_WINDOW;
use omnivox_core::text::{
    chunk_prepared_speech, prepare_speech_text_with_offsets, PreparedSpeechChunk,
};
use omnivox_core::TtsState;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy)]
pub struct PreparedTimelineActionPosition {
    pub chunk_index: usize,
    pub local_offset: u32,
    pub affinity: AnchorAffinity,
}

#[derive(Debug)]
pub struct PreparedTimelineSpanLayout {
    pub chunks: Vec<PreparedSpeechChunk>,
    pub action_positions: Vec<PreparedTimelineActionPosition>,
}

/// Validate the operational action limit before a structured presentation is
/// allowed to cancel active work or consume synthesis-queue capacity.
pub fn validate_presentation_timeline_action_windows(
    timeline: &PresentationTimelineEnvelope,
    state: &TtsState,
) -> Result<(), String> {
    let actions_by_span = index_timeline_actions(&timeline.actions);
    for span in &timeline.spans {
        let Some(actions) = actions_by_span.get(&span.id) else {
            continue;
        };
        let layout = prepare_timeline_span_layout(span, actions, state);
        validate_timeline_span_layout(span.id, &layout)?;
    }
    Ok(())
}

/// Non-mutating admission preflight for all prepared windows, including text
/// escaping and capitalization actions on spans without explicit actions.
pub fn validate_presentation_timeline_v4_action_windows(
    timeline: &crate::timeline_v4::PresentationTimelineV4,
    state: &TtsState,
) -> Result<(), String> {
    let actions = index_timeline_actions(&timeline.actions);
    for span in &timeline.spans {
        let layout = prepare_timeline_text_layout(
            span.id(),
            span.text(),
            actions.get(&span.id()).map_or(&[], Vec::as_slice),
            state,
        );
        validate_timeline_span_layout(span.id(), &layout)?;
        for chunk in &layout.chunks {
            crate::marker_protocol::preflight_v3_utterance_text(timeline.dispatch_id, &chunk.text)
                .map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

pub fn index_timeline_actions(
    actions: &[PresentationTimelineAction],
) -> HashMap<u64, Vec<&PresentationTimelineAction>> {
    let mut actions_by_span = HashMap::new();
    for action in actions {
        actions_by_span
            .entry(action.position.span_id())
            .or_insert_with(Vec::new)
            .push(action);
    }
    actions_by_span
}

fn prepare_timeline_span_layout(
    span: &PresentationSpeechSpan,
    actions: &[&PresentationTimelineAction],
    state: &TtsState,
) -> PreparedTimelineSpanLayout {
    prepare_timeline_text_layout(span.id, &span.text, actions, state)
}

pub fn prepare_timeline_text_layout(
    id: u64,
    text: &str,
    actions: &[&PresentationTimelineAction],
    state: &TtsState,
) -> PreparedTimelineSpanLayout {
    let source_offsets = actions
        .iter()
        .filter_map(|action| match action.position {
            PresentationTimelinePosition::TextOffset { utf8_offset, .. } => Some(utf8_offset),
            PresentationTimelinePosition::SpanBoundary { .. } => None,
        })
        .collect::<Vec<_>>();
    let (mut prepared, mapped_offsets) =
        prepare_speech_text_with_offsets(text, state, &source_offsets);
    for (index, tone) in prepared.capitalization_tones.iter_mut().enumerate() {
        tone.id = format!("omnivox.cap.{}.{}", id, index);
    }
    let chunks = chunk_prepared_speech(prepared, state.max_chunk_words.get());
    let mut mapped_offset_index = 0_usize;
    let action_positions = actions
        .iter()
        .map(|action| {
            let (prepared_offset, affinity) = match action.position {
                PresentationTimelinePosition::SpanBoundary { affinity, .. } => match affinity {
                    PresentationAffinity::Before => (0, AnchorAffinity::Before),
                    PresentationAffinity::After => (
                        chunks.last().map_or(0, |chunk| chunk.source_end),
                        AnchorAffinity::After,
                    ),
                },
                PresentationTimelinePosition::TextOffset { affinity, .. } => {
                    let offset = mapped_offsets[mapped_offset_index];
                    mapped_offset_index += 1;
                    (
                        offset,
                        match affinity {
                            PresentationAffinity::Before => AnchorAffinity::Before,
                            PresentationAffinity::After => AnchorAffinity::After,
                        },
                    )
                }
            };
            let chunk_index = locate_timeline_chunk(&chunks, prepared_offset, affinity);
            let chunk = &chunks[chunk_index];
            PreparedTimelineActionPosition {
                chunk_index,
                local_offset: prepared_offset.clamp(chunk.source_start, chunk.source_end)
                    - chunk.source_start,
                affinity,
            }
        })
        .collect();
    PreparedTimelineSpanLayout {
        chunks,
        action_positions,
    }
}

pub fn validate_timeline_span_layout(
    span_id: u64,
    layout: &PreparedTimelineSpanLayout,
) -> Result<(), String> {
    let max_window_actions = MAX_TIMELINE_ACTIONS_PER_SPEECH_WINDOW
        .min(MAX_SYNTHESIS_ANCHORS)
        .min(MAX_TIMELINE_ACTIONS_PER_WINDOW);
    let mut action_counts = layout
        .chunks
        .iter()
        .map(|chunk| chunk.capitalization_tones.len())
        .collect::<Vec<_>>();
    for position in &layout.action_positions {
        action_counts[position.chunk_index] += 1;
    }
    for (chunk_index, action_count) in action_counts.into_iter().enumerate() {
        if action_count > max_window_actions {
            return Err(format!(
                "span {span_id} chunk {} contains {action_count} actions including capitalization anchors; maximum is {max_window_actions}",
                chunk_index + 1
            ));
        }
    }
    Ok(())
}

fn locate_timeline_chunk(
    chunks: &[PreparedSpeechChunk],
    offset: u32,
    affinity: AnchorAffinity,
) -> usize {
    match affinity {
        AnchorAffinity::Before => chunks
            .partition_point(|chunk| chunk.source_end <= offset)
            .min(chunks.len() - 1),
        AnchorAffinity::After => chunks
            .partition_point(|chunk| chunk.source_start < offset)
            .saturating_sub(1),
    }
}
