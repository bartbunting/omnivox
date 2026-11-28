//! Text processing: punctuation expansion, CamelCase splitting, chunking, rate mapping.

use crate::punctuation::PunctuationTable;
#[cfg(test)]
use crate::punctuation::PunctuationTables;
#[cfg(test)]
use crate::state::PunctuationLevel;
use crate::TtsState;
use once_cell::sync::Lazy;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq)]
pub struct CapitalizationTone {
    pub id: String,
    pub text_offset: u32,
    pub frequency_hz: f32,
    pub duration_ms: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PreparedSpeechText {
    pub text: String,
    pub capitalization_tones: Vec<CapitalizationTone>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PreparedSpeechChunk {
    pub text: String,
    pub capitalization_tones: Vec<CapitalizationTone>,
    /// UTF-8 range in the complete prepared speech text.
    pub source_start: u32,
    pub source_end: u32,
}

// ---------------------------------------------------------------------------
// Compiled regexes (one-time cost)
// ---------------------------------------------------------------------------

pub(crate) static VOICE_RE: Lazy<regex::Regex> =
    Lazy::new(|| regex::Regex::new(r"\[\{voice\s+([^\}]+)\}\]").expect("invalid voice regex"));

pub(crate) static PITCH_RE: Lazy<regex::Regex> =
    Lazy::new(|| regex::Regex::new(r"\[\[pitch\s+([^\]]+)\]\]").expect("invalid pitch regex"));

pub(crate) static LOGICAL_VOICE_RE: Lazy<regex::Regex> = Lazy::new(|| {
    regex::Regex::new(r"\[\[logical_voice\s+([A-Za-z0-9_.-]{1,128})\]\]")
        .expect("invalid logical voice regex")
});

/// Preserve the uppercase cue while sending lowercase spelling to the voice.
pub fn prepare_isolated_letter(text: &str) -> (String, bool) {
    (
        text.chars().flat_map(char::to_lowercase).collect(),
        text.chars().next().is_some_and(char::is_uppercase),
    )
}

// ---------------------------------------------------------------------------
// Chunking
// ---------------------------------------------------------------------------

/// Split prepared speech without losing capitalization anchor offsets.
pub fn chunk_prepared_speech(
    prepared: PreparedSpeechText,
    max_words: usize,
) -> Vec<PreparedSpeechChunk> {
    let spans = word_spans(&prepared.text);
    if spans.len() <= max_words || max_words == 0 {
        return vec![PreparedSpeechChunk {
            source_start: 0,
            source_end: prepared.text.len() as u32,
            text: prepared.text,
            capitalization_tones: prepared.capitalization_tones,
        }];
    }

    let mut chunks = Vec::new();
    let mut first_word = 0;
    while first_word < spans.len() {
        let hard_end = (first_word + max_words).min(spans.len());
        let word_end = if hard_end == spans.len() {
            hard_end
        } else {
            preferred_chunk_end(&prepared.text, &spans, first_word, hard_end)
        };
        let start = spans[first_word].0;
        let end = spans[word_end - 1].1;
        let capitalization_tones = prepared
            .capitalization_tones
            .iter()
            .filter(|tone| {
                let offset = tone.text_offset as usize;
                offset >= start && offset < end
            })
            .cloned()
            .map(|mut tone| {
                tone.text_offset -= start as u32;
                tone
            })
            .collect();
        chunks.push(PreparedSpeechChunk {
            text: prepared.text[start..end].to_owned(),
            capitalization_tones,
            source_start: start as u32,
            source_end: end as u32,
        });
        first_word = word_end;
    }
    chunks
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChunkBoundary {
    Sentence,
    Clause,
}

fn preferred_chunk_end(
    text: &str,
    spans: &[(usize, usize)],
    first_word: usize,
    hard_end: usize,
) -> usize {
    let mut sentence = None;
    let mut clause = None;
    for word_index in first_word..hard_end {
        match boundary_after_word(text, spans, word_index) {
            Some(ChunkBoundary::Sentence) => sentence = Some(word_index + 1),
            Some(ChunkBoundary::Clause) => clause = Some(word_index + 1),
            None => {}
        }
    }
    sentence.or(clause).unwrap_or(hard_end)
}

fn boundary_after_word(
    text: &str,
    spans: &[(usize, usize)],
    word_index: usize,
) -> Option<ChunkBoundary> {
    let (_, end) = spans[word_index];
    if let Some((next_start, _)) = spans.get(word_index + 1) {
        if text[end..*next_start]
            .chars()
            .any(|character| character == '\r' || character == '\n')
        {
            return Some(ChunkBoundary::Sentence);
        }
    }

    let (start, end) = spans[word_index];
    let last = text[start..end]
        .trim_end_matches(is_boundary_closer)
        .chars()
        .next_back()?;
    if matches!(last, '.' | '!' | '?' | '…' | '。' | '！' | '？') {
        Some(ChunkBoundary::Sentence)
    } else if matches!(last, ',' | ';' | ':' | '—' | '–') {
        Some(ChunkBoundary::Clause)
    } else {
        None
    }
}

fn is_boundary_closer(character: char) -> bool {
    matches!(character, '\'' | '"' | '’' | '”' | ')' | ']' | '}')
}

fn word_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut start = None;
    for (offset, character) in text.char_indices() {
        if character.is_whitespace() {
            if let Some(start) = start.take() {
                spans.push((start, offset));
            }
        } else if start.is_none() {
            start = Some(offset);
        }
    }
    if let Some(start) = start {
        spans.push((start, text.len()));
    }
    spans
}

// ---------------------------------------------------------------------------
// Punctuation expansion
// ---------------------------------------------------------------------------

/// Emacspeak's in-band separator for a short boundary inside speech text.
const LEGACY_SPEECH_SEPARATOR: &str = "[*]";

/// Replace punctuation characters with spoken names based on the active level.
///
/// The reserved Emacspeak `[*]` separator is collapsed to a space before its
/// component punctuation can be expanded.  Legacy character names such as
/// `question[*]mark` therefore remain engine-neutral speech text.
#[cfg(test)]
fn apply_punctuation(text: &str, level: PunctuationLevel, tables: &PunctuationTables) -> String {
    apply_punctuation_table(text, tables.table(level))
}

fn apply_punctuation_table(text: &str, table: &PunctuationTable) -> String {
    let mut result = String::with_capacity(text.len());
    let mut position = 0;

    while position < text.len() {
        if text[position..].starts_with(LEGACY_SPEECH_SEPARATOR) {
            result.push(' ');
            position += LEGACY_SPEECH_SEPARATOR.len();
            continue;
        }

        let character = text[position..]
            .chars()
            .next()
            .expect("position must remain within speech text");
        let replacement = table.get(&character).and_then(Option::as_deref);

        match replacement {
            Some(spoken) => {
                result.push(' ');
                result.push_str(spoken);
                result.push(' ');
            }
            None => result.push(character),
        }
        position += character.len_utf8();
    }

    result
}

// ---------------------------------------------------------------------------
// CamelCase splitting
// ---------------------------------------------------------------------------

/// Insert a space before each uppercase letter that follows a lowercase letter.
///
/// This splits CamelCase identifiers (e.g. `helloWorld` → `hello World`)
/// while leaving acronyms intact (e.g. `HTTPServer` → `HTTPServer`).
/// Matches the behaviour of SwiftMac's `(?<=[a-z])(?=[A-Z])` pattern.
pub fn insert_space_before_uppercase(input: &str) -> String {
    let mut result = String::with_capacity(input.len() * 2);
    let mut prev_lower = false;
    for c in input.chars() {
        if c.is_uppercase() && prev_lower {
            result.push(' ');
        }
        prev_lower = c.is_lowercase();
        result.push(c);
    }
    result
}

// ---------------------------------------------------------------------------
// Text preprocessing
// ---------------------------------------------------------------------------

/// Apply speech preprocessing without inferring capitalization presentation.
///
/// Semantic presentations carry capitalization actions explicitly.  The
/// legacy text path therefore preserves case and leaves the tone list empty.
pub fn prepare_speech_text(text: &str, state: &TtsState) -> PreparedSpeechText {
    let mut processed = apply_punctuation_table(text, state.punctuation_table());
    if state.split_caps {
        processed = insert_space_before_uppercase(&processed);
    }
    PreparedSpeechText {
        text: processed,
        capitalization_tones: Vec::new(),
    }
}

/// Apply speech preprocessing and remap caller-requested UTF-8 boundaries.
///
/// The returned offsets are in the prepared text and retain input order.
/// Callers must supply valid UTF-8 boundaries in `text`.
pub fn prepare_speech_text_with_offsets(
    text: &str,
    state: &TtsState,
    offsets: &[u32],
) -> (PreparedSpeechText, Vec<u32>) {
    debug_assert!(offsets.iter().all(|offset| {
        let offset = *offset as usize;
        offset <= text.len() && text.is_char_boundary(offset)
    }));
    let (punctuated, offsets) =
        apply_punctuation_with_offsets(text, state.punctuation_table(), offsets);
    let (split, offsets) = if state.split_caps {
        insert_space_before_uppercase_with_offsets(&punctuated, &offsets)
    } else {
        (punctuated, offsets)
    };
    (
        PreparedSpeechText {
            text: split,
            capitalization_tones: Vec::new(),
        },
        offsets,
    )
}

struct OffsetMapper {
    pending: Vec<(usize, usize)>,
    next: usize,
    mapped: Vec<u32>,
}

impl OffsetMapper {
    fn new(offsets: &[u32]) -> Self {
        let mut pending = offsets
            .iter()
            .enumerate()
            .map(|(index, offset)| (*offset as usize, index))
            .collect::<Vec<_>>();
        pending.sort_by_key(|(offset, _)| *offset);
        Self {
            pending,
            next: 0,
            mapped: vec![0_u32; offsets.len()],
        }
    }

    fn record(&mut self, input: usize, output: usize) {
        debug_assert!(
            self.pending
                .get(self.next)
                .is_none_or(|(offset, _)| *offset >= input),
            "valid UTF-8 offsets must be visited in source order"
        );
        while self
            .pending
            .get(self.next)
            .is_some_and(|(offset, _)| *offset == input)
        {
            let (_, original_index) = self.pending[self.next];
            self.mapped[original_index] = output as u32;
            self.next += 1;
        }
    }

    fn finish(self) -> Vec<u32> {
        debug_assert_eq!(self.next, self.pending.len());
        self.mapped
    }
}

fn apply_punctuation_with_offsets(
    text: &str,
    table: &PunctuationTable,
    offsets: &[u32],
) -> (String, Vec<u32>) {
    let mut output = String::with_capacity(text.len());
    let mut mapped = OffsetMapper::new(offsets);
    let mut position = 0;
    while position < text.len() {
        mapped.record(position, output.len());
        if text[position..].starts_with(LEGACY_SPEECH_SEPARATOR) {
            output.push(' ');
            for boundary in 1..=LEGACY_SPEECH_SEPARATOR.len() {
                mapped.record(position + boundary, output.len());
            }
            position += LEGACY_SPEECH_SEPARATOR.len();
            continue;
        }

        let character = text[position..]
            .chars()
            .next()
            .expect("position must remain within speech text");
        if let Some(replacement) = table.get(&character).and_then(Option::as_deref) {
            output.push(' ');
            output.push_str(replacement);
            output.push(' ');
        } else {
            output.push(character);
        }
        position += character.len_utf8();
    }
    mapped.record(text.len(), output.len());
    (output, mapped.finish())
}

fn insert_space_before_uppercase_with_offsets(text: &str, offsets: &[u32]) -> (String, Vec<u32>) {
    let mut output = String::with_capacity(text.len() * 2);
    let mut mapped = OffsetMapper::new(offsets);
    let mut previous_lower = false;
    for (position, character) in text.char_indices() {
        if character.is_uppercase() && previous_lower {
            output.push(' ');
        }
        mapped.record(position, output.len());
        previous_lower = character.is_lowercase();
        output.push(character);
    }
    mapped.record(text.len(), output.len());
    (output, mapped.finish())
}

// ---------------------------------------------------------------------------
// Inline-code extraction (voice / pitch codes in queue items)
// ---------------------------------------------------------------------------

pub(crate) fn extract_regex_group(re: &regex::Regex, text: &str) -> Option<String> {
    re.captures(text)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

pub fn extract_voice(codes: &str) -> Option<String> {
    extract_regex_group(&VOICE_RE, codes)
}

pub fn extract_pitch(codes: &str) -> Option<f32> {
    extract_regex_group(&PITCH_RE, codes).and_then(|s| crate::command::parse_finite_float(&s).ok())
}

pub fn extract_logical_voice(codes: &str) -> Option<String> {
    extract_regex_group(&LOGICAL_VOICE_RE, codes)
}

// ---------------------------------------------------------------------------
// Path helpers
// ---------------------------------------------------------------------------

pub fn home_dir() -> Option<std::ffi::OsString> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
}

/// Decode the double-quoted Tcl word emitted by Emacsvox for a resource path.
///
/// Unquoted and brace-delimited command arguments have already been normalized
/// by the protocol parser and are returned unchanged. Backslashes in unquoted
/// paths must remain untouched so native Windows paths continue to work.
fn decode_tcl_resource_word(argument: &str) -> Result<String, String> {
    if !argument.starts_with('"') {
        return Ok(argument.to_string());
    }
    if argument.len() < 2 || !argument.ends_with('"') {
        return Err("unterminated double-quoted Tcl resource path".to_string());
    }

    let mut decoded = String::with_capacity(argument.len().saturating_sub(2));
    let mut chars = argument[1..argument.len() - 1].chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            decoded.push(ch);
            continue;
        }

        let escaped = chars
            .next()
            .ok_or_else(|| "trailing backslash in Tcl resource path".to_string())?;
        match escaped {
            '\\' => decoded.push('\\'),
            '"' => decoded.push('"'),
            '$' => decoded.push('$'),
            '[' => decoded.push('['),
            'n' => decoded.push('\n'),
            'r' => decoded.push('\r'),
            't' => decoded.push('\t'),
            'u' => {
                let mut value = 0_u32;
                for _ in 0..4 {
                    let digit = chars
                        .next()
                        .ok_or_else(|| "incomplete \\u escape in Tcl resource path".to_string())?;
                    value = value * 16
                        + digit
                            .to_digit(16)
                            .ok_or_else(|| "invalid \\u escape in Tcl resource path".to_string())?;
                }
                let character = char::from_u32(value)
                    .ok_or_else(|| "invalid Unicode scalar in Tcl resource path".to_string())?;
                if character == '\0' {
                    return Err("Tcl resource path cannot contain NUL".to_string());
                }
                decoded.push(character);
            }
            other => {
                return Err(format!("unsupported Tcl escape \\{other} in resource path"));
            }
        }
    }

    Ok(decoded)
}

pub fn expand_tilde(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = home_dir() {
            return PathBuf::from(home).join(rest);
        }
    } else if path == "~" {
        if let Some(home) = home_dir() {
            return PathBuf::from(home);
        }
    }
    PathBuf::from(path)
}

/// Parse one resource path argument and expand a leading home-directory marker.
pub fn parse_resource_path(argument: &str) -> Result<PathBuf, String> {
    decode_tcl_resource_word(argument).map(|path| expand_tilde(&path))
}

// ---------------------------------------------------------------------------
// Rate normalisation
// ---------------------------------------------------------------------------

/// Normalise an Emacspeak speech rate to the internal [0.0, 2.0] float scale.
///
/// Emacspeak sends integer rates (e.g. 50 = normal, 100 = fast).  Values above
/// 1.0 are divided by 100.  The upper bound is 2.0 so that engines supporting
/// it (Piper) can reach ~10× speed. eSpeak and WinRT clamp internally; other
/// native limits are platform-specific.
pub fn normalize_rate(rate: f32) -> f32 {
    let r = if rate > 1.0 { rate / 100.0 } else { rate };
    r.clamp(0.0, 2.0)
}

/// Per-chunk leading/trailing silence padding scaled by speech rate.
///
/// Slower rates get slightly more padding to avoid clipping.
pub fn rate_scaled_padding(rate: f32) -> f32 {
    let rate = rate.clamp(0.0, 1.0);
    0.002 + 0.013 * (1.0 - rate)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const ASCII_PUNCTUATION_CONTRACT: &[(char, &str, PunctuationLevel)] = &[
        ('!', "bang", PunctuationLevel::Some),
        ('"', "quote", PunctuationLevel::Some),
        ('#', "pound", PunctuationLevel::Some),
        ('$', "dollar", PunctuationLevel::None),
        ('%', "percent", PunctuationLevel::None),
        ('&', "ampersand", PunctuationLevel::All),
        ('\'', "apostrophe", PunctuationLevel::All),
        ('(', "left paren", PunctuationLevel::Some),
        (')', "right paren", PunctuationLevel::Some),
        ('*', "star", PunctuationLevel::Some),
        ('+', "plus", PunctuationLevel::Some),
        (',', "comma", PunctuationLevel::All),
        ('-', "dash", PunctuationLevel::Some),
        ('.', "dot", PunctuationLevel::All),
        ('/', "slash", PunctuationLevel::Some),
        (':', "colon", PunctuationLevel::Some),
        (';', "semicolon", PunctuationLevel::Some),
        ('<', "less than", PunctuationLevel::Some),
        ('=', "equals", PunctuationLevel::Some),
        ('>', "greater than", PunctuationLevel::Some),
        ('?', "question", PunctuationLevel::All),
        ('@', "at", PunctuationLevel::All),
        ('[', "left bracket", PunctuationLevel::All),
        ('\\', "backslash", PunctuationLevel::Some),
        (']', "right bracket", PunctuationLevel::All),
        ('^', "caret", PunctuationLevel::Some),
        ('_', "underline", PunctuationLevel::All),
        ('`', "backquote", PunctuationLevel::Some),
        ('{', "left brace", PunctuationLevel::All),
        ('|', "pipe", PunctuationLevel::All),
        ('}', "right brace", PunctuationLevel::All),
        ('~', "tilde", PunctuationLevel::Some),
    ];

    #[test]
    fn named_profile_preserves_source_offsets_and_reset_builtins() {
        use crate::punctuation::PunctuationProfile;
        use std::sync::Arc;
        let mut state = TtsState::default();
        let mut table = state.punctuation_tables.some.clone();
        table.insert('’', Some("quote".into()));
        Arc::make_mut(&mut state.punctuation_tables)
            .profiles
            .insert(
                "prose".into(),
                PunctuationProfile {
                    fallback: PunctuationLevel::Some,
                    table,
                },
            );
        state.punctuation_profile = Some("prose".into());
        state.split_caps = false;
        let source = "café’s 日本";
        let offsets = [0, 5, 8, 10, source.len() as u32];
        let plain = prepare_speech_text(source, &state);
        let (prepared, mapped) = prepare_speech_text_with_offsets(source, &state, &offsets);
        assert_eq!(plain.text, "café quote s 日本");
        assert_eq!(plain, prepared);
        assert_eq!(mapped, vec![0, 5, 12, 14, plain.text.len() as u32]);
        let admitted = state.clone();
        state.reset();
        assert!(state.punctuation_profile.is_none());
        assert!(state.punctuation_tables.profiles.contains_key("prose"));
        assert_eq!(prepare_speech_text(source, &admitted).text, plain.text);
    }

    fn punctuation_level_includes(level: PunctuationLevel, minimum: PunctuationLevel) -> bool {
        match level {
            PunctuationLevel::None => minimum == PunctuationLevel::None,
            PunctuationLevel::Some => minimum != PunctuationLevel::All,
            PunctuationLevel::All => true,
        }
    }

    #[test]
    fn test_insert_space_before_uppercase() {
        assert_eq!(insert_space_before_uppercase("helloWorld"), "hello World");
        assert_eq!(
            insert_space_before_uppercase("CamelCaseIdentifier"),
            "Camel Case Identifier"
        );
        assert_eq!(insert_space_before_uppercase("HTTPServer"), "HTTPServer");
        assert_eq!(
            insert_space_before_uppercase("isHTTPMethod"),
            "is HTTPMethod"
        );
        assert_eq!(insert_space_before_uppercase("lowercase"), "lowercase");
    }

    #[test]
    fn queued_preparation_does_not_infer_capitalization_actions() {
        let state = TtsState {
            punctuation_level: PunctuationLevel::None,
            split_caps: false,
            ..TtsState::default()
        };
        let prepared = prepare_speech_text("Hello camelCase ABC A1", &state);

        assert_eq!(prepared.text, "Hello camelCase ABC A1");
        assert!(prepared.capitalization_tones.is_empty());
    }

    #[test]
    fn prepared_chunking_rebases_capitalization_offsets() {
        let prepared = PreparedSpeechText {
            text: "One two  Three four".to_owned(),
            capitalization_tones: vec![
                CapitalizationTone {
                    id: "first".to_owned(),
                    text_offset: 0,
                    frequency_hz: 440.0,
                    duration_ms: 20,
                },
                CapitalizationTone {
                    id: "third".to_owned(),
                    text_offset: 9,
                    frequency_hz: 440.0,
                    duration_ms: 20,
                },
            ],
        };

        let chunks = chunk_prepared_speech(prepared, 2);

        assert_eq!(chunks[0].text, "One two");
        assert_eq!((chunks[0].source_start, chunks[0].source_end), (0, 7));
        assert_eq!(chunks[0].capitalization_tones[0].text_offset, 0);
        assert_eq!(chunks[1].text, "Three four");
        assert_eq!((chunks[1].source_start, chunks[1].source_end), (9, 19));
        assert_eq!(chunks[1].capitalization_tones[0].text_offset, 0);
    }

    #[test]
    fn default_chunking_keeps_the_clause_after_a_comma_together() {
        let state = TtsState {
            punctuation_level: PunctuationLevel::None,
            ..TtsState::default()
        };
        let first = "If followed by improved data and performance criteria in the years to come,";
        let second = "the vast amount of new building and rebuilding activity which lies ahead \
                      will produce an environment that can be enjoyed by all of our citizens.";
        let prepared = prepare_speech_text(&format!("{first} {second}"), &state);
        let chunks = chunk_prepared_speech(prepared, state.max_chunk_words.get());

        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].text, first);
        assert_eq!(chunks[1].text, second);
    }

    #[test]
    fn prepared_chunking_prefers_sentences_then_clauses() {
        let prepared = PreparedSpeechText {
            text: "One two three. Four five six seven, eight nine ten eleven twelve".to_owned(),
            capitalization_tones: Vec::new(),
        };

        let chunks = chunk_prepared_speech(prepared, 5);

        assert_eq!(
            chunks
                .iter()
                .map(|chunk| chunk.text.as_str())
                .collect::<Vec<_>>(),
            vec![
                "One two three.",
                "Four five six seven,",
                "eight nine ten eleven twelve"
            ]
        );
        assert!(chunks
            .iter()
            .all(|chunk| word_spans(&chunk.text).len() <= 5));
    }

    #[test]
    fn prepared_chunking_treats_newlines_and_unicode_closers_as_sentences() {
        let prepared = PreparedSpeechText {
            text: "First line\nSecond line continues here. “Really?” Third tail words".to_owned(),
            capitalization_tones: Vec::new(),
        };

        let chunks = chunk_prepared_speech(prepared, 5);

        assert_eq!(
            chunks
                .iter()
                .map(|chunk| chunk.text.as_str())
                .collect::<Vec<_>>(),
            vec![
                "First line",
                "Second line continues here. “Really?”",
                "Third tail words"
            ]
        );
        assert_eq!(
            chunks
                .iter()
                .map(|chunk| (chunk.source_start, chunk.source_end))
                .collect::<Vec<_>>(),
            vec![(0, 10), (11, 52), (53, 69)]
        );

        let quoted = chunk_prepared_speech(
            PreparedSpeechText {
                text: "“Really?” one two three four five".to_owned(),
                capitalization_tones: Vec::new(),
            },
            4,
        );
        assert_eq!(quoted[0].text, "“Really?”");
    }

    #[test]
    fn prepared_chunking_falls_back_to_the_hard_word_limit() {
        let prepared = PreparedSpeechText {
            text: "one two three four five six".to_owned(),
            capitalization_tones: Vec::new(),
        };

        let chunks = chunk_prepared_speech(prepared, 2);

        assert_eq!(
            chunks
                .iter()
                .map(|chunk| chunk.text.as_str())
                .collect::<Vec<_>>(),
            vec!["one two", "three four", "five six"]
        );
    }

    #[test]
    fn speech_preprocessing_remaps_requested_utf8_boundaries() {
        let state = TtsState {
            punctuation_level: PunctuationLevel::None,
            split_caps: true,
            ..TtsState::default()
        };
        let input = "cash$Value ABC";
        let (prepared, offsets) =
            prepare_speech_text_with_offsets(input, &state, &[4, 5, 11, input.len() as u32]);

        assert_eq!(prepared.text, "cash dollar Value ABC");
        assert!(prepared.text[offsets[0] as usize..].starts_with(" dollar "));
        assert!(prepared.text[offsets[1] as usize..].starts_with("Value"));
        assert!(prepared.text[offsets[2] as usize..].starts_with("ABC"));
        assert_eq!(offsets[3] as usize, prepared.text.len());
        assert_eq!(
            prepared,
            prepare_speech_text(input, &state),
            "tracking offsets must not change speech preparation"
        );
    }

    #[test]
    fn legacy_speech_separator_is_consumed_before_punctuation() {
        for level in [
            PunctuationLevel::None,
            PunctuationLevel::Some,
            PunctuationLevel::All,
        ] {
            assert_eq!(
                apply_punctuation("question[*]mark", level, &PunctuationTables::default()),
                "question mark"
            );
        }
    }

    #[test]
    fn legacy_speech_separator_remaps_utf8_boundaries() {
        let state = TtsState {
            punctuation_level: PunctuationLevel::All,
            split_caps: false,
            ..TtsState::default()
        };
        let input = "équestion[*]mark";
        let marker_start = "équestion".len() as u32;
        let marker_end = marker_start + LEGACY_SPEECH_SEPARATOR.len() as u32;
        let offsets = [
            0,
            "é".len() as u32,
            marker_start,
            marker_start + 1,
            marker_start + 2,
            marker_end,
            input.len() as u32,
        ];

        let (prepared, mapped) = prepare_speech_text_with_offsets(input, &state, &offsets);

        assert_eq!(prepared.text, "équestion mark");
        assert_eq!(mapped, vec![0, 2, 10, 11, 11, 11, 15]);
        assert_eq!(prepared, prepare_speech_text(input, &state));
    }

    #[test]
    fn test_extract_voice() {
        assert_eq!(
            extract_voice("[{voice en-US:Samantha}]"),
            Some("en-US:Samantha".to_string())
        );
        assert_eq!(
            extract_voice("[{voice en-GB:Daniel}]"),
            Some("en-GB:Daniel".to_string())
        );
        assert_eq!(extract_voice("no voice here"), None);
    }

    #[test]
    fn test_extract_pitch() {
        assert_eq!(extract_pitch("[[pitch 1.5]]"), Some(1.5f32));
        assert_eq!(extract_pitch("[[pitch 0.8]]"), Some(0.8f32));
        assert_eq!(extract_pitch("no pitch here"), None);
        for value in ["NaN", "inf", "-inf", "1e999"] {
            assert_eq!(extract_pitch(&format!("[[pitch {value}]]")), None);
        }
    }

    #[test]
    fn test_extract_logical_voice() {
        let codes = "[[logical_voice source-code]] [[pitch 1.2]]";
        assert_eq!(extract_logical_voice(codes).as_deref(), Some("source-code"));
        assert_eq!(
            extract_logical_voice("[[logical_voice invalid voice]]"),
            None
        );
        assert_eq!(extract_logical_voice("[[logical_voice ../invalid]]"), None);
    }

    #[test]
    fn ascii_punctuation_contract_is_exhaustive_at_every_level() {
        let ascii_punctuation = (b'!'..=b'~')
            .map(char::from)
            .filter(|character| character.is_ascii_punctuation())
            .collect::<Vec<_>>();

        assert_eq!(ASCII_PUNCTUATION_CONTRACT.len(), ascii_punctuation.len());
        for character in ascii_punctuation {
            let entries = ASCII_PUNCTUATION_CONTRACT
                .iter()
                .filter(|(candidate, _, _)| *candidate == character)
                .collect::<Vec<_>>();
            assert_eq!(entries.len(), 1, "contract entry for {character:?}");
            let (_, name, minimum) = entries[0];

            for level in [
                PunctuationLevel::None,
                PunctuationLevel::Some,
                PunctuationLevel::All,
            ] {
                let input = format!("left{character}right");
                let expected = if punctuation_level_includes(level, *minimum) {
                    format!("left {name} right")
                } else {
                    input.clone()
                };
                assert_eq!(
                    apply_punctuation(&input, level, &PunctuationTables::default()),
                    expected,
                    "punctuation {character:?} at level {level:?}"
                );
            }
        }
    }

    #[test]
    fn punctuation_contract_is_identical_with_structured_offsets() {
        for (character, _, _) in ASCII_PUNCTUATION_CONTRACT {
            let input = format!("éleft{character}right");
            let source_offsets = input
                .char_indices()
                .map(|(offset, _)| offset as u32)
                .chain(std::iter::once(input.len() as u32))
                .collect::<Vec<_>>();

            for level in [
                PunctuationLevel::None,
                PunctuationLevel::Some,
                PunctuationLevel::All,
            ] {
                let state = TtsState {
                    punctuation_level: level,
                    split_caps: false,
                    ..TtsState::default()
                };
                let plain = prepare_speech_text(&input, &state);
                let (tracked, mapped_offsets) =
                    prepare_speech_text_with_offsets(&input, &state, &source_offsets);
                let expected_offsets = source_offsets
                    .iter()
                    .map(|offset| {
                        apply_punctuation(
                            &input[..*offset as usize],
                            level,
                            &PunctuationTables::default(),
                        )
                        .len() as u32
                    })
                    .collect::<Vec<_>>();

                assert_eq!(tracked, plain, "punctuation {character:?} at {level:?}");
                assert_eq!(
                    mapped_offsets, expected_offsets,
                    "offsets for punctuation {character:?} at {level:?}"
                );
                assert!(mapped_offsets.iter().all(|offset| {
                    let offset = *offset as usize;
                    offset <= tracked.text.len() && tracked.text.is_char_boundary(offset)
                }));
            }
        }
    }

    #[test]
    fn default_apostrophes_preserve_prose_and_speak_at_all_without_configuration() {
        let text = "don't don’t donʼt ‘ ’";
        let mut state = TtsState {
            split_caps: false,
            punctuation_level: PunctuationLevel::None,
            ..TtsState::default()
        };
        assert_eq!(prepare_speech_text(text, &state).text, text);
        state.punctuation_level = PunctuationLevel::Some;
        assert_eq!(prepare_speech_text(text, &state).text, text);
        let expected =
            "don apostrophe t don apostrophe t don apostrophe t  apostrophe   apostrophe ";
        state.punctuation_level = PunctuationLevel::All;
        assert_eq!(prepare_speech_text(text, &state).text, expected);
        let (prepared, offsets) =
            prepare_speech_text_with_offsets(text, &state, &[0, text.len() as u32]);
        assert_eq!(prepared.text, expected);
        assert_eq!(offsets, [0, expected.len() as u32]);
    }

    #[test]
    fn configured_names_preservation_and_unicode_offsets_agree() {
        use std::sync::Arc;
        let mut tables = PunctuationTables::default();
        tables.some.insert('’', Some("apostrophe!".into()));
        tables.some.insert('!', Some("exclamation".into()));
        tables.some.insert('$', None);
        tables.some.insert('※', Some("reference mark".into()));
        let state = TtsState {
            punctuation_tables: Arc::new(tables),
            punctuation_level: PunctuationLevel::Some,
            split_caps: false,
            ..TtsState::default()
        };
        let input = "a’b$※![*]é";
        let expected = "a apostrophe! b$ reference mark  exclamation  é";
        // Unsorted, repeated boundaries include every byte boundary of [*].
        let mut offsets = input
            .char_indices()
            .map(|(i, _)| i as u32)
            .collect::<Vec<_>>();
        offsets.push(input.len() as u32);
        offsets.reverse();
        offsets.push(4);
        let (prepared, mapped) = prepare_speech_text_with_offsets(input, &state, &offsets);
        assert_eq!(prepared.text, expected);
        assert_eq!(prepare_speech_text(input, &state).text, expected);
        assert_eq!(offsets, [15, 13, 12, 11, 10, 9, 6, 5, 4, 1, 0, 4]);
        assert_eq!(mapped, [48, 46, 46, 46, 45, 32, 16, 15, 14, 1, 0, 14]);
    }

    #[test]
    fn unicode_defaults_name_common_forms_and_preserve_unlisted_characters() {
        let tables = PunctuationTables::default();
        let input = "alpha—“beta”…※";
        assert_eq!(
            apply_punctuation(input, PunctuationLevel::None, &tables),
            input
        );
        assert_eq!(
            apply_punctuation(input, PunctuationLevel::Some, &tables),
            "alpha em dash  quote beta quote …※"
        );
        assert_eq!(
            apply_punctuation(input, PunctuationLevel::All, &tables),
            "alpha em dash  quote beta quote  ellipsis ※"
        );
    }

    #[test]
    fn historical_tables_preserve_unicode_for_engine_prosody() {
        let input = "alpha—“beta”…";
        for level in [
            PunctuationLevel::None,
            PunctuationLevel::Some,
            PunctuationLevel::All,
        ] {
            assert_eq!(
                apply_punctuation(input, level, &PunctuationTables::legacy()),
                input
            );
        }
    }

    #[test]
    fn test_normalize_rate_normal() {
        assert!((normalize_rate(0.5) - 0.5).abs() < 0.001);
    }

    #[test]
    fn test_normalize_rate_integer_scale() {
        assert!((normalize_rate(50.0) - 0.5).abs() < 0.001);
        assert!((normalize_rate(100.0) - 1.0).abs() < 0.001);
        assert!((normalize_rate(150.0) - 1.5).abs() < 0.001);
        assert!((normalize_rate(200.0) - 2.0).abs() < 0.001);
    }

    #[test]
    fn test_normalize_rate_clamp() {
        assert_eq!(normalize_rate(-1.0), 0.0);
        assert!((normalize_rate(300.0) - 2.0).abs() < 0.001);
    }

    #[test]
    fn test_expand_tilde_no_tilde() {
        assert_eq!(
            expand_tilde("/absolute/path"),
            PathBuf::from("/absolute/path")
        );
    }

    #[test]
    fn test_parse_resource_path_decodes_emacsvox_tcl_word() {
        let encoded =
            r#""/tmp/cue space {brace} quote\" back\\slash; dollar\$ \[command] λ\n.ogg""#;
        let expected = "/tmp/cue space {brace} quote\" back\\slash; dollar$ [command] λ\n.ogg";
        assert_eq!(
            parse_resource_path(encoded).unwrap(),
            PathBuf::from(expected)
        );
    }

    #[test]
    fn test_parse_resource_path_preserves_unquoted_windows_backslashes() {
        let path = r"C:\Users\example\sounds\complete.ogg";
        assert_eq!(parse_resource_path(path).unwrap(), PathBuf::from(path));

        let encoded = r#""C:\\Users\\example\\sounds\\complete.ogg""#;
        assert_eq!(parse_resource_path(encoded).unwrap(), PathBuf::from(path));
    }

    #[test]
    fn test_parse_resource_path_rejects_malformed_tcl_word() {
        assert!(parse_resource_path(r#""unterminated"#).is_err());
        assert!(parse_resource_path(r#""bad\qescape""#).is_err());
        assert!(parse_resource_path(r#""nul\u0000path""#).is_err());
    }

    #[test]
    fn test_rate_scaled_padding() {
        let slow = rate_scaled_padding(0.0);
        let fast = rate_scaled_padding(1.0);
        assert!(slow > fast);
        assert!(slow <= 0.02);
        assert!(fast >= 0.001);
    }
}
