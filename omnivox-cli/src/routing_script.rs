//! Keep script-specific pronunciation local to a text fallback.

use super::{LogicalRoute, LogicalVoiceRoutingSnapshot, VoiceResolution, VoiceSelector};
use omnivox_core::text::PreparedSpeechChunk;
use omnivox_tts::contracts::TextRepertoire;
use omnivox_tts::resolver::{resolve_voice_with_permissions, ResolutionFailure, ResolutionReason};
use omnivox_tts::timeline_playback::TimelineChunkAction;
use omnivox_tts::AnchorAffinity;
use once_cell::sync::Lazy;
use regex::Regex;

// Keep marks with their base. Attach East Asian opening and closing punctuation
// to the run so that an unencodable quote cannot reroute the surrounding words.
static RUN: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?x)
        [\u{3000}[\u{3000}-\u{303F}\u{FF01}-\u{FF65}&&\p{Ps}]]*
        (?:[\p{Han}\p{Hiragana}\p{Katakana}\p{Hangul}][\p{M}ーｰﾞﾟ]*)+
        [\u{3000}・[\u{3000}-\u{303F}\u{FF01}-\u{FF65}&&[\p{Pe}\p{Po}]]]*",
    )
    .unwrap()
});
static KANA: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\p{Hiragana}\p{Katakana}]").unwrap());
static HANGUL: Lazy<Regex> = Lazy::new(|| Regex::new(r"\p{Hangul}").unwrap());

pub(super) fn contains_letters(text: &str) -> bool {
    !text.is_ascii() && RUN.is_match(text)
}

fn encoding_fallback(resolution: &VoiceResolution) -> bool {
    resolution
        .failed_attempts
        .iter()
        .any(|attempt| matches!(attempt.failure, ResolutionFailure::TextUnsupported { .. }))
}

impl LogicalVoiceRoutingSnapshot {
    pub(crate) fn needs_script_windows(
        &self,
        route: Option<&LogicalRoute>,
        chunks: &[PreparedSpeechChunk],
    ) -> bool {
        let Some(route) = route.filter(|_| !self.has_language()) else {
            return false;
        };
        // A previous chunk may already have switched to the fallback engine.
        if encoding_fallback(&route.resolution) {
            return true;
        }
        if route.realized.engine_id != "clarus" {
            return self.inventory.iter().any(|engine| {
                engine.id == route.realized.engine_id
                    && engine.capabilities.text_repertoire != TextRepertoire::Unicode
            });
        }
        // Keep a sentence together when the selected pack can read it all.
        let Some(definition) = self
            .definitions
            .iter()
            .find(|d| d.id == route.logical_voice_id)
        else {
            return false;
        };
        chunks.iter().any(|chunk| {
            contains_letters(&chunk.text)
                && !resolve_voice_with_permissions(
                    &self.inventory,
                    definition,
                    &self.fallback_policy,
                    Some(&chunk.text),
                    &self.engine_permissions,
                )
                .is_ok_and(|resolution| resolution.realized == route.realized)
        })
    }

    pub(super) fn prefer_script_voice(&self, resolution: &mut VoiceResolution, text: &str) {
        // Respect exact voices, property selectors, and the selected engine.
        let engine_default = match resolution.reason {
            ResolutionReason::PreferredEngine { .. } | ResolutionReason::FallbackEngine { .. } => {
                true
            }
            ResolutionReason::GlobalDefault => matches!(
                self.fallback_policy.global_default,
                Some(VoiceSelector::EngineDefault { .. })
            ),
            _ => false,
        };
        if !engine_default || !encoding_fallback(resolution) {
            return;
        }
        let text = text.trim();
        if RUN.find(text).is_none_or(|m| m.as_str() != text) {
            return;
        }
        // Han alone is ambiguous. Use Mandarin as the default reading, and
        // prefer the evidence of kana or Hangul when either accompanies Han.
        let tags: &[&str] = match (KANA.is_match(text), HANGUL.is_match(text)) {
            (true, false) => &["ja", "ja-JP"],
            (false, true) => &["ko", "ko-KR"],
            (false, false) => &["cmn", "zh-CN", "zh-Hans", "zh"],
            (true, true) => return,
        };
        let Some(engine) = self
            .inventory
            .iter()
            .find(|e| e.id == resolution.realized.engine_id)
        else {
            return;
        };
        let voice = tags.iter().find_map(|tag| {
            engine
                .voices
                .iter()
                .filter(|v| {
                    v.availability.is_available()
                        && v.language
                            .as_deref()
                            .is_some_and(|l| tag.eq_ignore_ascii_case(l))
                })
                .min_by_key(|v| (v.id != resolution.realized, &v.id.voice_id))
        });
        if let Some(voice) = voice {
            resolution.realized.clone_from(&voice.id);
        }
    }
}

// Bound the number of extra synthesis requests even for alternating scripts.
const MAX_RUNS: usize = 32;

fn boundaries(text: &str) -> Vec<usize> {
    let mut cuts = Vec::new();
    let mut end = 0;
    for (index, run) in RUN.find_iter(text).enumerate() {
        if index == MAX_RUNS {
            return Vec::new();
        }
        let has_words = !text[end..run.start()].trim().is_empty();
        if end != 0 && has_words {
            cuts.push(end);
        }
        if end != 0 || has_words {
            cuts.push(run.start());
        }
        end = run.end();
    }
    if end != 0 && !text[end..].trim().is_empty() {
        cuts.push(end);
    }
    cuts
}

type Window = (PreparedSpeechChunk, Vec<TimelineChunkAction>);

/// Split an already prepared window without repeating preprocessing or moving
/// an action across its boundary. Before belongs to the right, After to the left.
pub(crate) fn windows(
    enabled: bool,
    chunk: PreparedSpeechChunk,
    actions: Vec<TimelineChunkAction>,
) -> impl Iterator<Item = Window> {
    let cuts = if enabled && !chunk.text.is_ascii() {
        boundaries(&chunk.text)
    } else {
        Vec::new()
    };
    let (whole, parts) = if cuts.is_empty() {
        (Some((chunk, actions)), Vec::new())
    } else {
        (None, split(chunk, actions, &cuts))
    };
    whole.into_iter().chain(parts)
}

fn split(
    chunk: PreparedSpeechChunk,
    actions: Vec<TimelineChunkAction>,
    cuts: &[usize],
) -> Vec<Window> {
    let mut start = 0;
    let mut windows = Vec::with_capacity(cuts.len() + 1);
    for end in cuts.iter().copied().chain([chunk.text.len()]) {
        windows.push((
            PreparedSpeechChunk {
                text: chunk.text[start..end].to_owned(),
                capitalization_tones: Vec::new(),
                source_start: chunk.source_start + start as u32,
                source_end: chunk.source_start + end as u32,
            },
            Vec::new(),
        ));
        start = end;
    }
    for mut tone in chunk.capitalization_tones {
        let index = cuts.partition_point(|cut| *cut <= tone.text_offset as usize);
        let target = &mut windows[index].0;
        tone.text_offset -= target.source_start - chunk.source_start;
        target.capitalization_tones.push(tone);
    }
    for mut action in actions {
        let index = cuts.partition_point(|cut| match action.affinity {
            AnchorAffinity::Before => *cut <= action.text_offset as usize,
            AnchorAffinity::After => *cut < action.text_offset as usize,
        });
        let (target, actions) = &mut windows[index];
        action.text_offset -= target.source_start - chunk.source_start;
        actions.push(action);
    }
    windows
}

#[cfg(test)]
mod tests {
    use super::*;
    use omnivox_core::text::CapitalizationTone;
    use omnivox_tts::timeline_playback::TimelineChunkActionKind;

    fn chunk(text: &str) -> PreparedSpeechChunk {
        PreparedSpeechChunk {
            text: text.into(),
            capitalization_tones: Vec::new(),
            source_start: 11,
            source_end: 11 + text.len() as u32,
        }
    }

    #[test]
    fn script_windows_keep_utf8_offsets_cues_and_boundary_affinity() {
        let mut input = chunk("É 中文A");
        input.capitalization_tones.push(CapitalizationTone {
            id: "capital".into(),
            text_offset: 9,
            frequency_hz: 440.0,
            duration_ms: 50,
        });
        let action = |text_offset, affinity| TimelineChunkAction {
            id: format!("{text_offset}-{affinity:?}"),
            text_offset,
            affinity,
            kind: TimelineChunkActionKind::SemanticEvent,
        };
        use AnchorAffinity::{After, Before};
        let actions = vec![
            action(3, After),
            action(3, Before),
            action(6, Before),
            action(9, After),
            action(9, Before),
        ];
        let result = windows(true, input, actions).collect::<Vec<_>>();
        assert_eq!(
            result
                .iter()
                .map(|(w, _)| (w.text.as_str(), w.source_start, w.source_end))
                .collect::<Vec<_>>(),
            [("É ", 11, 14), ("中文", 14, 20), ("A", 20, 21)]
        );
        assert_eq!(
            result
                .iter()
                .map(|(_, a)| a
                    .iter()
                    .map(|x| (x.text_offset, x.affinity))
                    .collect::<Vec<_>>())
                .collect::<Vec<_>>(),
            [
                vec![(3, After)],
                vec![(0, Before), (3, Before), (6, After)],
                vec![(0, Before)]
            ]
        );
        assert_eq!(result[2].0.capitalization_tones[0].text_offset, 0);
    }

    #[test]
    fn script_windows_bound_alternation_and_keep_marks_with_their_base() {
        let texts = |enabled, text| {
            windows(enabled, chunk(text), vec![])
                .map(|(w, _)| w.text)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            texts(true, "a中\u{e0100}e\u{301}"),
            ["a", "中\u{e0100}", "e\u{301}"]
        );
        assert_eq!(texts(true, "  中文  "), ["  中文  "]);
        assert_eq!(texts(true, "中 文"), ["中 ", "文"]);
        assert_eq!(
            texts(true, "Read 中文。 Next"),
            ["Read ", "中文。", " Next"]
        );
        assert_eq!(
            texts(true, "A「日本語です」 end"),
            ["A", "「日本語です」", " end"]
        );
        assert_eq!(texts(true, "A中文，English"), ["A", "中文，", "English"]);
        assert_eq!(texts(true, "A中文, English"), ["A", "中文", ", English"]);
        assert_eq!(texts(false, "read 中文"), ["read 中文"]);
        assert_eq!(texts(true, "Élan — €"), ["Élan — €"]);
        let pathological = "a中".repeat(MAX_RUNS + 1);
        assert_eq!(texts(true, &pathological), [pathological]);
    }
}
