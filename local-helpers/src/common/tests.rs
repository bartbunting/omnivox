use super::*;
use omnivox_tts::{
    AnchorAffinity, AnchorResolution, AudioBuffer, RequestedAnchor, ResolvedAnchor,
    SynthesisMarker, TtsSettings,
};

pub fn request<S: Synth>(text: &str) -> SynthesisRequest {
    SynthesisRequest::new(
        text,
        TtsSettings {
            voice: S::VOICES[0].0.into(),
            ..Default::default()
        },
    )
}

struct Probe<'a> {
    engine: &'a dyn TtsEngine,
    rate: u32,
    frames: u64,
    blocks: usize,
    stop_after_first: bool,
    anchors: Vec<ResolvedAnchor>,
}

impl SynthesisStreamSink for Probe<'_> {
    fn select_mono_i16(&mut self, rate: u32) -> Result<bool, TtsError> {
        assert_eq!(rate, self.rate);
        Ok(true)
    }
    fn start(&mut self, start: SynthesisStreamStart) -> Result<(), TtsError> {
        assert!(self.engine.is_speaking());
        assert_eq!(start.engine_id, self.engine.descriptor().id);
        Ok(())
    }
    fn audio_mono_i16(&mut self, pcm: &[i16]) -> Result<(), TtsError> {
        assert!(!pcm.is_empty() && pcm.len() <= 1024);
        self.blocks += 1;
        self.frames += pcm.len() as u64;
        if self.stop_after_first {
            self.engine.stop();
        }
        Ok(())
    }
    fn audio(&mut self, _: AudioBuffer) -> Result<(), TtsError> {
        panic!("native sink received stereo PCM")
    }
    fn markers(
        &mut self,
        words: Vec<SynthesisMarker>,
        anchors: Vec<ResolvedAnchor>,
    ) -> Result<(), TtsError> {
        assert!(words.iter().all(|word| word.frame_offset >= self.frames));
        assert!(anchors
            .iter()
            .all(|a| a.frame_offset.unwrap() >= self.frames));
        self.anchors.extend(anchors);
        Ok(())
    }
}

pub fn contract<S: Synth>(synth: S) {
    let engine = Engine::new(synth);
    let text = "Read this line. Then read the next sentence.";
    let mid = text.find("Then").unwrap() as u32;
    let req = request::<S>(text)
        .with_anchors(vec![
            RequestedAnchor::new("start", 0, AnchorAffinity::Before),
            RequestedAnchor::new("one", mid, AnchorAffinity::Before),
            RequestedAnchor::new("two", mid, AnchorAffinity::After),
            RequestedAnchor::new("end", text.len() as u32, AnchorAffinity::After),
        ])
        .unwrap();
    let mut probe = Probe {
        engine: &engine,
        frames: 0,
        rate: S::RATE,
        blocks: 0,
        stop_after_first: true,
        anchors: vec![],
    };
    assert!(engine.synthesize_stream(&req, &mut probe).is_err());
    assert_eq!(probe.blocks, 1);
    assert!(!engine.is_speaking());
    probe.stop_after_first = false;
    probe.frames = 0;
    probe.anchors.clear();
    let done = engine.synthesize_stream(&req, &mut probe).unwrap();
    assert_eq!(done.frame_count, probe.frames);
    assert!(probe.blocks > 3);
    let [start, one, two, end] = probe.anchors.as_slice() else {
        panic!("missing anchor")
    };
    assert_eq!(start.frame_offset, Some(0));
    assert_eq!(end.frame_offset, Some(done.frame_count));
    assert_eq!(one.frame_offset, two.frame_offset);
    assert!(start.frame_offset < one.frame_offset && one.frame_offset < end.frame_offset);
    let accuracy = if S::ANCHORS == AnchorSupport::Exact {
        AnchorResolution::Exact
    } else {
        AnchorResolution::WordBoundary
    };
    assert_eq!(one.resolution, accuracy);
    let buffered = engine.synthesize(&req).unwrap();
    assert!(buffered.audio.samples.iter().any(|s| s.abs() > 0.001));
    assert_eq!(
        buffered.audio.frame_count() as u64,
        done.frame_count * 44_100 / u64::from(S::RATE)
    );
    for (canonical, native) in buffered.anchors.iter().zip(&probe.anchors) {
        assert_eq!(canonical.id, native.id);
        assert_eq!(
            canonical.frame_offset,
            native.frame_offset.map(|v| v * 44_100 / u64::from(S::RATE))
        );
    }
    let mut muted = req.clone();
    muted.settings.volume = 0.;
    let silence = engine.synthesize(&muted).unwrap();
    assert_eq!(silence.audio.frame_count(), buffered.audio.frame_count());
    assert!(silence.audio.samples.iter().all(|&s| s == 0.));
    let mut pitched = req.clone();
    pitched.settings.pitch = 1.25;
    assert!(engine.synthesize(&pitched).unwrap().audio.samples != buffered.audio.samples);
    if S::PITCH_RANGE {
        let mut flat = req.clone();
        flat.normalized_acss.pitch_range = Some(0.);
        assert!(engine.synthesize(&flat).unwrap().audio.samples != buffered.audio.samples);
    }
    let mut fast = req.clone();
    fast.settings.rate = 0.9;
    assert!(engine.synthesize(&fast).unwrap().audio.frame_count() < buffered.audio.frame_count());
    assert!(engine.synthesize(&req).unwrap().audio.samples == buffered.audio.samples);
    let token = SynthesisCancellationToken::new();
    token.cancel();
    assert!(engine
        .synthesize(&req.clone().with_cancellation(token))
        .is_err());
    let mut bad = req.clone();
    bad.settings.voice = "absent".into();
    assert!(matches!(
        engine.synthesize(&bad),
        Err(TtsError::VoiceNotFound(_))
    ));
    bad = req;
    bad.text = "embedded\0command".into();
    bad.anchors.clear();
    assert!(matches!(
        engine.synthesize(&bad),
        Err(TtsError::InvalidParameter(_))
    ));
}
