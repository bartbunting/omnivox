//! Pull Klatter audio and source positions together, including expansions.
mod common;

use common::{failed, Stream, Synth};
use klatter::{CancelHandle, Item, Pronunciations, Utterance, Voice};
use omnivox_tts::contracts::{AnchorSupport, TextRepertoire, VoiceGender};
use omnivox_tts::{SynthesisMarker, SynthesisMarkerKind, SynthesisRequest, TtsError};
use std::sync::Mutex;

#[derive(Default)]
struct Klatter {
    planning: Mutex<Option<CancelHandle>>,
}

// Native target WPM includes pauses and assumes a different text corpus.
fn wpm(rate: f32) -> f64 {
    omnivox_tts::rate_calibration::interpolate(
        rate,
        &[
            (0., 101.),
            (0.1, 123.4),
            (0.2, 157.),
            (0.3, 191.4),
            (0.4, 245.5),
            (0.5, 309.7),
            (0.6, 398.),
            (0.7, 490.5),
            (0.8, 634.),
            (0.9, 755.7),
            (1., 975.),
            (1.2, 1465.),
            (1.5, 2470.),
            (2., 4670.),
        ],
    )
    .into()
}

impl Synth for Klatter {
    const ID: &'static str = "klatter";
    const NAME: &'static str = "Klatter";
    const VERSION: &'static str = "0.1.0 (7142b0b6)";
    const VOICES: &'static [(&'static str, &'static str, Option<VoiceGender>)] =
        &[("en-us", "Klatter US English", None)];
    const RATE: u32 = 22_050;
    const REPERTOIRE: TextRepertoire = TextRepertoire::Windows1252;
    const ANCHORS: AnchorSupport = AnchorSupport::WordBoundary;
    const WORDS: bool = true;

    fn render(
        &self,
        request: &SynthesisRequest,
        _: usize,
        output: &mut Stream<'_>,
    ) -> Result<(), TtsError> {
        let settings = &request.settings;
        let voice = Voice {
            wpm: wpm(settings.rate),
            pitch_hz: Voice::default().pitch_hz * f64::from(settings.pitch.clamp(0.5, 2.0)),
            inflection: f64::from(
                request
                    .normalized_acss
                    .pitch_range
                    .unwrap_or(0.5)
                    .clamp(0., 1.),
            ) * 2.,
            volume: settings.volume.clamp(0., 1.).into(),
        };
        let mut items = Vec::new();
        let mut bases = Vec::new();
        let mut start = 0;
        for (offset, index) in output.offsets() {
            bases.push(start);
            items.push(Item::Text(&request.text[start..offset]));
            items.push(Item::Mark(index));
            start = offset;
        }
        bases.push(start);
        items.push(Item::Text(&request.text[start..]));
        let mut speech = Utterance::new(&items, Self::RATE, &voice, &Pronunciations::default())
            .map_err(failed)?;
        *self.planning.lock().map_err(failed)? = Some(speech.cancel_handle());
        let result = pull(&mut speech, &request.text, &bases, output);
        self.planning.lock().map_err(failed)?.take();
        result
    }

    fn interrupt(&self) {
        if let Ok(active) = self.planning.lock() {
            if let Some(handle) = active.as_ref() {
                handle.cancel();
            }
        }
    }
}

fn pull(
    speech: &mut Utterance,
    text: &str,
    bases: &[usize],
    output: &mut Stream<'_>,
) -> Result<(), TtsError> {
    let mut pcm = [0; 512];
    while !speech.is_finished() {
        output.check()?;
        let block = speech.render(&mut pcm);
        output.check()?;
        if block.samples == 0 && !speech.is_finished() {
            return Err(failed("Klatter stopped producing audio"));
        }
        let mut words = Vec::with_capacity(block.words.len());
        for word in block.words {
            // Even items are text fragments and odd items are native indexes.
            let base = *bases
                .get(word.item / 2)
                .ok_or_else(|| failed("invalid Klatter item"))?;
            let range = base + word.text_range.start..base + word.text_range.end;
            if word.item % 2 != 0 || range.is_empty() || text.get(range.clone()).is_none() {
                return Err(failed("invalid Klatter word position"));
            }
            words.push(SynthesisMarker {
                kind: SynthesisMarkerKind::Word,
                frame_offset: word.sample as u64,
                text_start: Some(range.start as u32),
                text_length: Some(range.len() as u32),
                value: None,
            });
        }
        output.block(&pcm[..block.samples], words, &block.marks)?;
    }
    output.check()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    common::run(Klatter::default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use common::{tests::request, Engine};
    use omnivox_tts::{AnchorAffinity, RequestedAnchor, TtsEngine};

    #[test]
    fn progressive_and_buffered_contract() {
        common::tests::contract(Klatter::default());
    }

    #[test]
    fn word_origins_survive_expansion_utf8_and_requested_marks() {
        let engine = Engine::new(Klatter::default());
        let text = "Don’t pay $12.50 to Dr. Smith on Jan. 1, 2026.";
        let amount = text.find('$').unwrap() as u32;
        let req = request::<Klatter>(text);
        let plain = engine.synthesize(&req).unwrap();
        let marked = engine
            .synthesize(
                &req.with_anchors(vec![
                    RequestedAnchor::new("amount", amount, AnchorAffinity::Before),
                    RequestedAnchor::new("inside", amount + 2, AnchorAffinity::Before),
                    RequestedAnchor::new(
                        "title",
                        text.find("Dr.").unwrap() as u32,
                        AnchorAffinity::After,
                    ),
                ])
                .unwrap(),
            )
            .unwrap();
        assert_eq!(marked.markers, plain.markers);
        assert!(plain.audio.samples == marked.audio.samples);
        let ranges: Vec<_> = marked
            .markers
            .iter()
            .map(|w| {
                let start = w.text_start.unwrap() as usize;
                &text[start..start + w.text_length.unwrap() as usize]
            })
            .collect();
        assert_eq!(ranges[0], "Don’t");
        assert_eq!(&ranges[2..7], &["$12.50"; 5]);
        assert_eq!(&ranges[7..10], &["to", "Dr.", "Smith"]);
        for (a, word) in marked.anchors.iter().zip([2, 7, 8]) {
            assert_eq!(a.frame_offset, Some(marked.markers[word].frame_offset));
        }
    }

    #[test]
    fn target_rate_is_monotone_and_bounded() {
        assert_eq!(wpm(f32::NAN), f64::from(309.7_f32));
        assert_eq!(wpm(-1.), 101.);
        assert_eq!(wpm(2.), 4670.);
        for i in 0..200 {
            assert!(wpm(i as f32 / 100.) <= wpm((i + 1) as f32 / 100.));
        }
    }
}
