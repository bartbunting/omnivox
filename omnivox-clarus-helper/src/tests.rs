use super::*;
use omnivox_tts::{
    AnchorAffinity, AudioBuffer, RequestedAnchor, ResolvedAnchor, SynthesisCancellationToken,
    SynthesisMarker, TtsSettings,
};

fn request(text: &str) -> SynthesisRequest {
    SynthesisRequest::new(
        text,
        TtsSettings {
            voice: "en-us:adult-male-1".into(),
            ..Default::default()
        },
    )
}
fn mark(id: &str, pos: usize) -> RequestedAnchor {
    RequestedAnchor::new(id, pos as u32, AnchorAffinity::Before)
}

#[test]
fn rate_is_monotone_bounded_and_matches_the_reference_voice() {
    let mut last = native::native_rate(-1.0);
    assert_eq!(last, 20);
    for i in 0..=2100 {
        let rate = native::native_rate(i as f32 / 1000.);
        assert!((last..=250).contains(&rate));
        last = rate;
    }
    assert_eq!(last, 250);
    assert_eq!(native::native_rate(0.5), 75);
    assert_eq!(native::native_rate(f32::NAN), 75);
}

#[test]
fn every_advertised_preset_exists_in_its_own_language() {
    let engine = Clarus::new(0);
    let voices = engine.available_voices();
    assert_eq!(voices.len(), 120);
    let expected = PRESETS.map(|(id, name, gender)| {
        (
            id.to_owned(),
            name.to_owned(),
            gender == VoiceGender::Female,
        )
    });
    for tag in LANGUAGES {
        assert_eq!(native::profiles(tag).unwrap(), expected, "{tag}");
    }
    for voice in voices {
        let mut req = request("1");
        req.settings.voice = voice.identifier.clone();
        let result = engine.synthesize(&req).unwrap();
        assert_eq!(result.actual_voice.unwrap().voice_id, voice.identifier);
        assert!(
            result.audio.samples.iter().any(|x| x.abs() > 0.001),
            "{}",
            voice.identifier
        );
    }
    let mut req = request("日本語のテストです。");
    req.settings.voice = "ja-jp:adult-female-1".into();
    assert!(engine
        .synthesize(&req)
        .unwrap()
        .audio
        .samples
        .iter()
        .any(|x| x.abs() > 0.001));
    req.settings.voice = "en-au:adult-female-1".into();
    assert!(matches!(
        engine.synthesize(&req),
        Err(TtsError::VoiceNotFound(_))
    ));
}

#[test]
fn native_marks_cover_utf8_and_shared_boundaries() {
    let engine = Clarus::new(0);
    let text = "The café is open. Try the next door.";
    let middle = text.find("Try").unwrap();
    let mut req = request(text);
    req.anchors = vec![
        mark("start", 0),
        mark("a", middle),
        mark("b", middle),
        mark("end", text.len()),
    ];
    let result = engine.synthesize(&req).unwrap();
    let offsets: Vec<_> = result
        .anchors
        .iter()
        .map(|a| a.frame_offset.unwrap())
        .collect();
    assert_eq!(offsets[0], 0);
    assert_eq!(offsets[1], offsets[2]);
    assert!(offsets[1] > 0 && offsets[1] < offsets[3]);
    assert_eq!(offsets[3], result.audio.frame_count() as u64);
    req.anchors = vec![mark("invalid", text.find('é').unwrap() + 1)];
    assert!(matches!(
        engine.synthesize(&req),
        Err(TtsError::InvalidParameter(_))
    ));
    let mut empty = request("");
    empty.anchors = vec![mark("empty", 0)];
    assert_eq!(
        engine.synthesize(&empty).unwrap().anchors[0].frame_offset,
        Some(0)
    );
}

#[test]
fn native_controls_and_replacement_are_independent() {
    let engine = Clarus::new(0);
    let req = request("The water is better today. Please read the next line.");
    let reference = engine.synthesize(&req).unwrap().audio;
    let mut changed = req.clone();
    changed.settings.rate = 0.8;
    assert!(engine.synthesize(&changed).unwrap().audio.frame_count() < reference.frame_count());
    changed.settings.volume = 0.;
    assert!(engine
        .synthesize(&changed)
        .unwrap()
        .audio
        .samples
        .iter()
        .all(|s| *s == 0.));
    assert_eq!(
        engine.synthesize(&req).unwrap().audio.samples,
        reference.samples
    );
    assert_ne!(
        Clarus::new(2).synthesize(&req).unwrap().audio.samples,
        reference.samples
    );
}

struct Interrupt<'a> {
    engine: &'a Clarus,
    calls: usize,
    reject: bool,
}
impl SynthesisStreamSink for Interrupt<'_> {
    fn start(&mut self, _: SynthesisStreamStart) -> Result<(), TtsError> {
        Ok(())
    }
    fn markers(&mut self, _: Vec<SynthesisMarker>, _: Vec<ResolvedAnchor>) -> Result<(), TtsError> {
        Ok(())
    }
    fn audio(&mut self, _: AudioBuffer) -> Result<(), TtsError> {
        self.calls += 1;
        if self.reject {
            return Err(failed("downstream failure"));
        }
        assert!(self.engine.is_speaking());
        std::thread::scope(|scope| {
            scope.spawn(|| self.engine.stop());
        });
        Ok(())
    }
}
#[test]
fn stop_and_sink_failure_release_the_engine() {
    let engine = Clarus::new(0);
    let mut req = request(&"Do not finish this long message. ".repeat(100));
    for reject in [true, false] {
        let mut sink = Interrupt {
            engine: &engine,
            calls: 0,
            reject,
        };
        let error = engine.synthesize_stream(&req, &mut sink).unwrap_err();
        if reject {
            assert!(error.to_string().contains("downstream failure"))
        }
        assert_eq!(sink.calls, 1);
        assert!(!engine.is_speaking());
        assert!(!engine
            .synthesize(&request("Next."))
            .unwrap()
            .audio
            .is_empty());
    }
    let cancelled = SynthesisCancellationToken::new();
    cancelled.cancel();
    req.cancellation = Some(cancelled);
    assert!(engine.synthesize(&req).is_err());
}
