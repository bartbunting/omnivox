//! Glottis announces planned segment numbers before producing their samples.
mod common;

use common::{failed, Stream, Synth};
use glottis::{Speaker, SpeechSink, VOICES};
use omnivox_tts::contracts::{AnchorSupport, TextRepertoire, VoiceGender};
use omnivox_tts::{SynthesisRequest, TtsError};
use std::collections::VecDeque;
use std::fmt::Write;
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

struct Glottis;

fn speed(rate: f32) -> f32 {
    omnivox_tts::rate_calibration::interpolate(
        rate,
        &[
            (0., 0.552),
            (0.1, 0.677),
            (0.2, 0.866),
            (0.3, 1.061),
            (0.4, 1.34),
            (0.5, 1.647),
            (0.6, 2.076),
            (0.7, 2.535),
            (0.8, 3.257),
            (0.9, 3.871),
            (0.92, 4.),
        ],
    )
}

fn marked_text(text: &str, marks: impl Iterator<Item = (usize, u32)>) -> String {
    fn plain(out: &mut String, text: &str) {
        // Only our numeric markers may reach the inline command parser.
        let mut chars = text.chars().peekable();
        while let Some(ch) = chars.next() {
            match ch {
                '[' if chars.next_if_eq(&'[').is_some() => out.push_str("\\[["),
                c if c.is_control() || c.is_whitespace() => out.push(' '),
                c => out.push(c),
            }
        }
    }
    let mut out = String::with_capacity(text.len());
    let mut prev = 0;
    for (pos, id) in marks {
        plain(&mut out, &text[prev..pos]);
        write!(out, "[[mark {id}]] ").unwrap();
        prev = pos;
    }
    plain(&mut out, &text[prev..]);
    out
}

impl Synth for Glottis {
    const ID: &'static str = "glottis";
    const NAME: &'static str = "Glottis TTS";
    const VERSION: &'static str = "1.2.0 (5ff823f8)";
    const VOICES: &'static [(&'static str, &'static str, Option<VoiceGender>)] = &[
        ("male", "Male", Some(VoiceGender::Male)),
        ("large-head", "Large head", None),
        ("female", "Female", Some(VoiceGender::Female)),
        ("child", "Child", None),
        ("giant", "Giant", None),
        ("tiny-head", "Deep voice with a tiny head", None),
        ("pulled-apart", "Pulled apart", None),
        ("shaky", "Shaky", None),
    ];
    const RATE: u32 = glottis::SAMPLE_RATE;
    const REPERTOIRE: TextRepertoire = TextRepertoire::Windows1252;
    const ANCHORS: AnchorSupport = AnchorSupport::WordBoundary;

    fn render(
        &self,
        request: &SynthesisRequest,
        preset: usize,
        output: &mut Stream<'_>,
    ) -> Result<(), TtsError> {
        let mut speaker = Speaker::new();
        let mut voice = VOICES[preset];
        voice.f0 *= request.settings.pitch.clamp(0.5, 2.);
        voice.range *= request
            .normalized_acss
            .pitch_range
            .unwrap_or(0.5)
            .clamp(0., 1.)
            * 2.;
        speaker.set_voice(voice);
        speaker.rate = speed(request.settings.rate);
        let text = marked_text(&request.text, output.offsets());
        output.check()?;
        let mut sink = Samples {
            output,
            volume: request.settings.volume.clamp(0., 1.),
            pending: VecDeque::new(),
            marks: Vec::new(),
            pcm: Vec::with_capacity(512),
            frames: 0,
        };
        // Glottis awaits only our synchronous sample callback. Treat an
        // unexpected suspension as a failure instead of spinning on it.
        let render = async move {
            speaker.speak(&text, &mut sink).await?;
            speaker.finish(&mut sink).await?;
            // A mark following the last spoken word can name a segment
            // with no samples. Resolve that boundary at the final frame.
            sink.resolve(usize::MAX);
            sink.flush()
        };
        match pin!(render).poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(result) => result,
            Poll::Pending => Err(failed("unexpected suspension in Glottis")),
        }
    }
}

struct Samples<'a, 'b> {
    output: &'a mut Stream<'b>,
    volume: f32,
    pending: VecDeque<(u32, usize)>,
    marks: Vec<(u32, usize)>,
    pcm: Vec<i16>,
    frames: usize,
}

impl Samples<'_, '_> {
    fn resolve(&mut self, segment: usize) {
        while self.pending.front().is_some_and(|&(_, seg)| seg <= segment) {
            let (id, _) = self.pending.pop_front().unwrap();
            self.marks.push((id, self.frames));
        }
    }

    fn flush(&mut self) -> Result<(), TtsError> {
        self.output.block(&self.pcm, Vec::new(), &self.marks)?;
        self.pcm.clear();
        self.marks.clear();
        Ok(())
    }
}

impl SpeechSink for Samples<'_, '_> {
    type Error = TtsError;

    fn mark(&mut self, id: u32, segment: usize) {
        self.pending.push_back((id, segment));
    }

    async fn sample(&mut self, sample: f32, segment: usize) -> Result<(), TtsError> {
        self.resolve(segment);
        self.pcm.push(glottis::to_i16(sample * self.volume));
        self.frames += 1;
        if self.pcm.len() == 512 {
            self.flush()?;
        }
        Ok(())
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    common::run(Glottis)
}

#[cfg(test)]
mod tests {
    use super::*;
    use common::{tests::request, Engine};
    use omnivox_tts::{AnchorAffinity, RequestedAnchor, TtsEngine};

    #[test]
    fn progressive_and_buffered_contract() {
        common::tests::contract(Glottis);
    }

    #[test]
    fn speed_respects_the_native_fourfold_limit() {
        assert_eq!(speed(f32::NAN), speed(0.5));
        assert!(speed(-1.) >= 0.5);
        assert_eq!(speed(0.92), 4.);
        assert_eq!(speed(2.), 4.);
        for i in 0..200 {
            assert!(speed(i as f32 / 100.) <= speed((i + 1) as f32 / 100.));
        }
    }

    #[test]
    fn high_rate_marks_follow_segments_without_changing_samples() {
        let engine = Engine::new(Glottis);
        let text = "Three fresh fish. Fish for six.";
        let anchors: Vec<_> = text
            .match_indices(' ')
            .enumerate()
            .map(|(id, (i, _))| {
                RequestedAnchor::new(id.to_string(), (i + 1) as u32, AnchorAffinity::Before)
            })
            .collect();
        assert_eq!(Glottis::VOICES.len(), VOICES.len());
        for &(voice, ..) in Glottis::VOICES {
            let mut req = request::<Glottis>(text);
            req.settings.voice = voice.into();
            req.settings.rate = 2.;
            let plain = engine.synthesize(&req).unwrap();
            let marked = engine
                .synthesize(&req.with_anchors(anchors.clone()).unwrap())
                .unwrap();
            assert!(plain.audio.samples == marked.audio.samples, "{voice}");
            let frames: Vec<_> = marked
                .anchors
                .iter()
                .map(|a| a.frame_offset.unwrap())
                .collect();
            assert_eq!(frames.len(), anchors.len());
            assert!(
                frames[0] > 0 && frames.windows(2).all(|f| f[0] < f[1]),
                "{voice} {frames:?}"
            );
            assert!(frames.last().unwrap() < &(marked.audio.frame_count() as u64));
        }
    }

    #[test]
    fn spoken_text_cannot_change_voices_or_create_marks() {
        let engine = Engine::new(Glottis);
        for text in [
            "[[mark 1]] text",
            "try [[[mark 3]]] now",
            r"\[[mark 7]] word",
            "[[rate 4]] [[voice 3]] hello",
        ] {
            let safe = marked_text(text, std::iter::empty());
            assert!(!glottis::normalize(&safe).contains("[["), "{safe}");
            let speech = engine.synthesize(&request::<Glottis>(text)).unwrap();
            assert!(speech.anchors.is_empty() && !speech.audio.is_empty());
        }
    }
}
