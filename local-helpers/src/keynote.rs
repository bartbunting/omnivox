//! Local English Keynote Gold via BeSTspeech C89 (1995 B32 tables).
mod common;
#[path = "keynote/native.rs"]
mod native;

use common::{failed, Stream, Synth};
use omnivox_tts::contracts::{AnchorSupport, TextRepertoire, VoiceGender};
use omnivox_tts::{SynthesisRequest, TtsError};
use std::ffi::CString;
use std::fmt::Write;

struct Keynote;

// Native rate changes segment duration. More negative values speak faster.
fn duration(rate: f32) -> i32 {
    omnivox_tts::rate_calibration::interpolate(
        rate,
        &[
            (0., 84.),
            (0.1, 48.),
            (0.2, 12.),
            (0.25, 0.),
            (0.3, -11.),
            (0.4, -35.),
            (0.5, -50.),
            (0.6, -69.),
            (0.7, -80.),
        ],
    )
    .round() as i32
}

fn encode(
    request: &SynthesisRequest,
    marks: impl Iterator<Item = (usize, u32)>,
) -> Result<CString, TtsError> {
    let rate = duration(request.settings.rate);
    let pitch = (80. * request.settings.pitch).round().clamp(43., 600.) as i32;
    let range = request
        .normalized_acss
        .pitch_range
        .unwrap_or(0.5)
        .clamp(0., 1.)
        - 0.5;
    let top = (range * if range < 0. { 200. } else { 300. }).round() as i32;
    // Even the nominal defaults for ~f and ~h change the original sound.
    // Leave both alone on a fresh engine. Set inflection after pitch, as
    // changing pitch resets it.
    let mut input = format!("~r{rate}]");
    if pitch != 80 {
        write!(input, "~f{pitch}]").unwrap();
    }
    if top != 0 {
        write!(input, "~h{top}]").unwrap();
    }
    let mut start = 0;
    for (pos, id) in marks {
        plain(&mut input, &request.text[start..pos]);
        let id = u16::try_from(id).map_err(failed)?;
        write!(input, "~i{id}]").unwrap();
        start = pos;
    }
    plain(&mut input, &request.text[start..]);
    CString::new(input).map_err(failed)
}

// This front end expects ASCII. Translate only after dividing the original
// UTF-8 text at the chosen boundaries. Never forward an inline command.
fn plain(out: &mut String, text: &str) {
    for c in text.chars() {
        let replacement = match c {
            '~' => " tilde ",
            ' '..='}' => {
                out.push(c);
                continue;
            }
            '‘' | '’' | '‚' | '´' => "'",
            '“' | '”' | '„' | '«' | '»' => "\"",
            '–' | '—' => " - ",
            '…' => "...",
            'À'..='Å' => "A",
            'à'..='å' => "a",
            'Æ' => "AE",
            'æ' => "ae",
            'Ç' => "C",
            'ç' => "c",
            'Ð' => "D",
            'ð' => "d",
            'È'..='Ë' => "E",
            'è'..='ë' => "e",
            'Ì'..='Ï' => "I",
            'ì'..='ï' => "i",
            'Ñ' => "N",
            'ñ' => "n",
            'Ò'..='Ö' | 'Ø' => "O",
            'ò'..='ö' | 'ø' => "o",
            'Œ' => "OE",
            'œ' => "oe",
            'Š' => "S",
            'š' => "s",
            'ß' => "ss",
            'Þ' => "Th",
            'þ' => "th",
            'Ù'..='Ü' => "U",
            'ù'..='ü' => "u",
            'Ý' | 'Ÿ' => "Y",
            'ý' | 'ÿ' => "y",
            'Ž' => "Z",
            'ž' => "z",
            '€' => " euros ",
            '£' => " pounds ",
            '¢' => " cents ",
            '¥' => " yen ",
            '©' => " copyright ",
            '®' => " registered ",
            '™' => " trademark ",
            '°' => " degrees ",
            '×' => " times ",
            '÷' => " divided by ",
            '±' => " plus or minus ",
            '¼' => " one quarter ",
            '½' => " one half ",
            '¾' => " three quarters ",
            _ => " ",
        };
        out.push_str(replacement);
    }
}

impl Synth for Keynote {
    const ID: &'static str = "keynote";
    const NAME: &'static str = "Keynote Gold";
    const VERSION: &'static str = "BeSTspeech C89 (6c1ab44f)";
    const VOICES: &'static [(&'static str, &'static str, Option<VoiceGender>)] =
        &[("en-us", "Keynote Gold US English", None)];
    const RATE: u32 = 11_025;
    const REPERTOIRE: TextRepertoire = TextRepertoire::Windows1252;
    const ANCHORS: AnchorSupport = AnchorSupport::WordBoundary;

    fn render(
        &self,
        request: &SynthesisRequest,
        _: usize,
        output: &mut Stream<'_>,
    ) -> Result<(), TtsError> {
        let text = encode(request, output.offsets())?;
        native::speak(&text, request.settings.volume.clamp(0., 1.), output)
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    common::run(Keynote)
}

#[cfg(test)]
mod tests {
    use super::*;
    use common::{tests::request, Engine};
    use omnivox_tts::{AnchorAffinity, RequestedAnchor, TtsEngine};

    #[test]
    fn progressive_and_buffered_contract() {
        common::tests::contract(Keynote);
    }

    #[test]
    fn duration_is_bounded_and_decreases_with_host_rate() {
        assert_eq!(duration(-1.), 84);
        assert_eq!(duration(0.25), 0);
        assert_eq!(duration(f32::NAN), -50);
        assert_eq!(duration(0.7), -80);
        assert_eq!(duration(2.), -80);
        for i in 0..200 {
            assert!(duration(i as f32 / 100.) >= duration((i + 1) as f32 / 100.));
        }
    }

    #[test]
    fn unmodified_pitch_and_range_preserve_native_audio() {
        let req = request::<Keynote>("Next line.");
        let plain =
            CString::new(format!("~r{}]{}", duration(req.settings.rate), req.text)).unwrap();
        assert_eq!(encode(&req, std::iter::empty()).unwrap(), plain);
    }

    #[test]
    fn commands_cannot_enter_through_spoken_text_or_anchor_ids() {
        let engine = Engine::new(Keynote);
        let text = "Café ~i77] ~r-80] ~| next word.";
        let at = text.find("next").unwrap();
        let req = request::<Keynote>(text);
        let encoded = encode(&req, [(at, 1)].into_iter()).unwrap();
        let encoded = encoded.to_str().unwrap();
        assert!(encoded.is_ascii() && encoded.ends_with("~i1]next word."));
        assert!(!encoded.contains("~i77]") && !encoded.contains("~|"));
        let marked = req
            .with_anchors(vec![RequestedAnchor::new(
                "~i98]",
                at as u32,
                AnchorAffinity::Before,
            )])
            .unwrap();
        let result = engine.synthesize(&marked).unwrap();
        assert_eq!(result.anchors.len(), 1);
        assert_eq!(result.anchors[0].id, "~i98]");
        assert!(result.anchors[0].frame_offset.unwrap() > 0);
    }

    #[test]
    fn indexes_leave_ordinary_audio_intact_at_a_fast_rate() {
        let engine = Engine::new(Keynote);
        let text = "The café is open. Please read the next line.";
        let mut req = request::<Keynote>(text);
        req.settings.rate = 1.;
        let unmarked = engine.synthesize(&req).unwrap();
        let anchors = text
            .match_indices(' ')
            .enumerate()
            .map(|(id, (i, _))| {
                RequestedAnchor::new(id.to_string(), (i + 1) as u32, AnchorAffinity::Before)
            })
            .collect();
        let marked = engine
            .synthesize(&req.with_anchors(anchors).unwrap())
            .unwrap();
        assert!(unmarked.audio.samples == marked.audio.samples);
        assert!(marked
            .anchors
            .windows(2)
            .all(|a| a[0].frame_offset < a[1].frame_offset));
    }
}
