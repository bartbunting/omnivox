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
    let engine = Clarus::new(Settings::default());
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
    let engine = Clarus::new(Settings::default());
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
    let engine = Clarus::new(Settings::default());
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
        Clarus::new(Settings {
            clarity: settings::Clarity::Full,
            ..Default::default()
        })
        .synthesize(&req)
        .unwrap()
        .audio
        .samples,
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
    let engine = Clarus::new(Settings::default());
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
        let previous_opens = engine.runtime.opens();
        let next = request("Next.");
        let recovered = engine.synthesize(&next).unwrap();
        assert_eq!(engine.runtime.opens(), previous_opens + 1);
        let fresh = Clarus::new(Settings::default()).synthesize(&next).unwrap();
        assert_eq!(recovered.audio.samples, fresh.audio.samples);
    }
    let cancelled = SynthesisCancellationToken::new();
    cancelled.cancel();
    req.cancellation = Some(cancelled);
    assert!(engine.synthesize(&req).is_err());
}

use omnivox_tts::helper_protocol::parameters::{ApplicationStatus, UnavailablePolicy};
use omnivox_tts::native_parameters::{NativePatch, NativeValue};
use omnivox_tts::voice_choices::Adjustment;

fn parameters(engine: &Clarus) -> VoiceParameters {
    let result = engine
        .engine_parameters(CatalogueQuery {
            engine_id: ID.into(),
            voice_id: Some("en-us:adult-male-1".into()),
            cursor: None,
            expected_catalogue_revision: None,
        })
        .unwrap();
    result.validate().unwrap();
    let CatalogueResult::Ready {
        identity,
        parameters,
        ..
    } = result
    else {
        panic!("missing catalogue")
    };
    assert_eq!(parameters.len(), 5);
    VoiceParameters {
        native: NativePatch {
            engine_id: ID.into(),
            schema_id: identity.schema_id.clone(),
            parameters: Default::default(),
        },
        expected_identity: identity,
        context_dimensions: vec![],
        unavailable_policy: UnavailablePolicy::Require,
    }
}

#[test]
fn voice_controls_apply_and_reset_without_reopening() {
    let engine = Clarus::new(Settings::default());
    let mut p = parameters(&engine);
    assert_eq!(engine.runtime.opens(), 0);
    let mut req = request("The water is better today. Six fresh fish for fifty friends.");
    req.anchors = vec![
        mark("middle", req.text.find("Six").unwrap()),
        mark("end", req.text.len()),
    ];
    let reference = engine.synthesize(&req).unwrap();
    for (name, value) in [
        ("wideband", NativeValue::Boolean(true)),
        ("clarity", NativeValue::Enum("full".into())),
        ("head-size", NativeValue::Integer(90)),
        ("roughness", NativeValue::Integer(90)),
        ("breathiness", NativeValue::Integer(90)),
    ] {
        p.native.parameters.insert(
            name.into(),
            Adjustment::Set {
                value: value.clone(),
            },
        );
        let (custom, receipt) = engine.synthesize_with_parameters(&req, &p).unwrap();
        assert_eq!(receipt.status, ApplicationStatus::Applied);
        assert_ne!(custom.audio.samples, reference.audio.samples, "{name}");
        let explanation = engine
            .explain_voice_parameters(ExplanationSource::Applied {
                plan_id: receipt.plan_id.unwrap(),
            })
            .unwrap();
        let ExplanationResult::Ready { parameters, .. } = explanation else {
            panic!("missing receipt")
        };
        assert_eq!(
            parameters.iter().find(|x| x.id == name).unwrap().value,
            Some(value)
        );
        assert_eq!(
            custom.anchors[1].frame_offset,
            Some(custom.audio.frame_count() as u64)
        );
        assert!(custom.anchors[0].frame_offset.unwrap() > 0);
        p.native
            .parameters
            .insert(name.into(), Adjustment::Default {});
        let (reset, _) = engine.synthesize_with_parameters(&req, &p).unwrap();
        assert_eq!(reset.audio.samples, reference.audio.samples, "reset {name}");
        assert_eq!(reset.anchors, reference.anchors);
    }
    assert_eq!(engine.runtime.opens(), 1);
    req.settings.voice = "en-us:adult-female-1".into();
    let switched = engine.synthesize(&req).unwrap();
    assert_eq!(engine.runtime.opens(), 1);
    assert_eq!(
        switched.audio.samples,
        Clarus::new(Settings::default())
            .synthesize(&req)
            .unwrap()
            .audio
            .samples
    );
    req.settings.voice = "en-gb:adult-male-1".into();
    engine.synthesize(&req).unwrap();
    assert_eq!(engine.runtime.opens(), 2);
}

#[test]
fn voice_overrides_can_disable_helper_defaults_and_restore_them() {
    let engine = Clarus::new(Settings {
        wideband: true,
        clarity: settings::Clarity::Auto,
        ..Default::default()
    });
    let mut req = request("Six fresh fish, five thick slices.");
    req.settings.rate = 1.0;
    let baseline = Clarus::new(Settings::default()).synthesize(&req).unwrap();
    let configured = engine.synthesize(&req).unwrap();
    assert_ne!(configured.audio.samples, baseline.audio.samples);
    let mut p = parameters(&engine);
    for (id, value) in [
        ("wideband", NativeValue::Boolean(false)),
        ("clarity", NativeValue::Enum("natural".into())),
    ] {
        p.native
            .parameters
            .insert(id.into(), Adjustment::Set { value });
    }
    let (overridden, _) = engine.synthesize_with_parameters(&req, &p).unwrap();
    assert_eq!(overridden.audio.samples, baseline.audio.samples);
    for value in p.native.parameters.values_mut() {
        *value = Adjustment::Default {};
    }
    let (reset, _) = engine.synthesize_with_parameters(&req, &p).unwrap();
    assert_eq!(reset.audio.samples, configured.audio.samples);
    assert_eq!(engine.runtime.opens(), 1);
}

#[test]
fn native_validation_and_fallback_precede_rendering() {
    let engine = Clarus::new(Settings::default());
    let mut p = parameters(&engine);
    let req = request("Hello.");
    for (id, value) in [
        ("head-size", NativeValue::Integer(101)),
        ("breathiness", NativeValue::Integer(-1)),
        ("wideband", NativeValue::Integer(1)),
        ("clarity", NativeValue::Enum("odd".into())),
        ("unknown", NativeValue::Boolean(true)),
    ] {
        p.native
            .parameters
            .insert(id.into(), Adjustment::Set { value });
        assert!(engine.synthesize_with_parameters(&req, &p).is_err(), "{id}");
        p.native.parameters.clear();
    }
    p.expected_identity.runtime_generation += 1;
    assert!(engine.synthesize_with_parameters(&req, &p).is_err());
    assert_eq!(engine.runtime.opens(), 0);
    p.unavailable_policy = UnavailablePolicy::CommonOnly;
    let (result, receipt) = engine.synthesize_with_parameters(&req, &p).unwrap();
    assert_eq!(receipt.status, ApplicationStatus::CommonOnly);
    assert_eq!(
        result.audio.samples,
        engine.synthesize(&req).unwrap().audio.samples
    );
}

#[test]
fn preload_is_explicit_and_adaptive_clarity_is_opt_in() {
    use settings::Clarity;
    let parse = |args: &[&str]| Options::parse(args.iter().map(|s| s.to_string()));
    let options = parse(&["--preload", "en-us", "--wideband", "--clarity", "auto"]).unwrap();
    assert_eq!(options.preload, Some("en-US"));
    native::preload(options.preload.unwrap()).unwrap();
    assert_eq!(options.defaults.sample_rate(), 22050);
    for (rate, level) in [(0.69, 0), (0.70, 1), (0.94, 1), (0.95, 2), (2.0, 2)] {
        assert_eq!(options.defaults.clarity.level(rate), level);
    }
    let default = parse(&[]).unwrap();
    assert_eq!(default.preload, None);
    assert_eq!(default.defaults.sample_rate(), 11025);
    assert_eq!(default.defaults.clarity, Clarity::Natural);
    for args in [
        &["--preload", "en-AU"][..],
        &["--preload"],
        &["--clarity", "3"],
        &["--wideband", "--wideband"],
        &["--clarity", "1", "--clarity", "2"],
        &["--arbitrary"],
    ] {
        assert!(parse(args).is_err());
    }
}
