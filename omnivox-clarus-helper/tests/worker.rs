//! Exercise the actual helper process through the worker's negotiated client.
use omnivox_tts::engine_parameters::{CatalogueQuery, CatalogueResult};
use omnivox_tts::helper_engine::{HelperEngineConfig, HelperTtsEngine};
use omnivox_tts::helper_protocol::parameters::{
    ApplicationStatus, ExplanationResult, ExplanationSource, UnavailablePolicy, VoiceParameters,
};
use omnivox_tts::native_parameters::{NativePatch, NativeValue};
use omnivox_tts::voice_choices::Adjustment;
use omnivox_tts::{
    AnchorAffinity, AudioBuffer, RequestedAnchor, ResolvedAnchor, SynthesisMarker,
    SynthesisRequest, SynthesisStreamSink, SynthesisStreamStart, TtsEngine, TtsError, TtsSettings,
};

#[derive(Default)]
struct Playback {
    samples: Vec<f32>,
    anchors: Vec<ResolvedAnchor>,
}

impl SynthesisStreamSink for Playback {
    fn start(&mut self, _: SynthesisStreamStart) -> Result<(), TtsError> {
        Ok(())
    }
    fn audio(&mut self, window: AudioBuffer) -> Result<(), TtsError> {
        self.samples.extend(window.samples);
        Ok(())
    }
    fn markers(
        &mut self,
        _: Vec<SynthesisMarker>,
        anchors: Vec<ResolvedAnchor>,
    ) -> Result<(), TtsError> {
        self.anchors.extend(anchors);
        Ok(())
    }
}

#[test]
fn native_voice_edits_round_trip_over_one_live_connection() {
    let mut config = HelperEngineConfig::new("clarus", env!("CARGO_BIN_EXE_omnivox-clarus-helper"));
    config.arguments = vec![
        "--preload".into(),
        "en-GB".into(),
        "--clarity".into(),
        "auto".into(),
    ];
    let engine = HelperTtsEngine::new(config).unwrap();
    let epoch = engine.parameter_cache_epoch().unwrap();
    let voice = "en-gb:adult-male-1";
    let query = CatalogueQuery {
        engine_id: "clarus".into(),
        voice_id: Some(voice.into()),
        cursor: None,
        expected_catalogue_revision: None,
    };
    let CatalogueResult::Ready {
        identity,
        parameters,
        ..
    } = engine.engine_parameters(query).unwrap()
    else {
        panic!("unavailable")
    };
    assert_eq!(parameters.len(), 5);
    let text = "Six fresh fish. Five thick slices.";
    let mut req = SynthesisRequest::new(
        text,
        TtsSettings {
            voice: voice.into(),
            rate: 0.82,
            ..Default::default()
        },
    );
    req.anchors = vec![
        RequestedAnchor::new("start", 0, AnchorAffinity::Before),
        RequestedAnchor::new(
            "second",
            text.find("Five").unwrap() as u32,
            AnchorAffinity::Before,
        ),
        RequestedAnchor::new("end", text.len() as u32, AnchorAffinity::Before),
    ];
    let reference = engine.synthesize(&req).unwrap();
    let mut patch = VoiceParameters {
        native: NativePatch {
            engine_id: "clarus".into(),
            schema_id: identity.schema_id.clone(),
            parameters: [
                (
                    "wideband".to_owned(),
                    Adjustment::Set {
                        value: NativeValue::Boolean(true),
                    },
                ),
                (
                    "head-size".to_owned(),
                    Adjustment::Set {
                        value: NativeValue::Integer(69),
                    },
                ),
                (
                    "clarity".to_owned(),
                    Adjustment::Set {
                        value: NativeValue::Enum("full".into()),
                    },
                ),
            ]
            .into_iter()
            .collect(),
        },
        expected_identity: identity,
        context_dimensions: vec![],
        unavailable_policy: UnavailablePolicy::Require,
    };
    let (custom, receipt) = engine.synthesize_with_parameters(&req, &patch).unwrap();
    assert_eq!(receipt.status, ApplicationStatus::Applied);
    assert_ne!(custom.audio.samples, reference.audio.samples);
    assert_eq!(custom.actual_voice, reference.actual_voice);
    // The same native clock and full filter tail must reach both a streaming
    // playback consumer and a buffered caller such as --dump-wav.
    for (result, parameters) in [(&reference, None), (&custom, Some(&patch))] {
        let mut playback = Playback::default();
        let completion = if let Some(parameters) = parameters {
            engine
                .synthesize_stream_with_parameters(&req, parameters, &mut playback, &mut |_| {})
                .unwrap()
        } else {
            engine.synthesize_stream(&req, &mut playback).unwrap()
        };
        assert_eq!(completion.frame_count, result.audio.frame_count() as u64);
        assert_eq!(playback.samples, result.audio.samples);
        assert_eq!(playback.anchors, result.anchors);
        result.validate(&req).unwrap();
        assert_eq!(result.anchors[0].frame_offset, Some(0));
        let middle = result.anchors[1].frame_offset.unwrap();
        let end = result.audio.frame_count() as u64;
        assert!(middle > 0 && middle < end);
        assert_eq!(result.anchors[2].frame_offset, Some(end));
    }
    let explanation = engine
        .explain_voice_parameters(ExplanationSource::Applied {
            plan_id: receipt.plan_id.unwrap(),
        })
        .unwrap();
    let ExplanationResult::Ready { parameters, .. } = explanation else {
        panic!("missing explanation")
    };
    assert!(parameters
        .iter()
        .any(|p| p.id == "wideband" && p.value == Some(NativeValue::Boolean(true))));
    patch.expected_identity.runtime_generation += 1;
    assert!(engine.synthesize_with_parameters(&req, &patch).is_err());
    patch.unavailable_policy = UnavailablePolicy::CommonOnly;
    let (fallback, receipt) = engine.synthesize_with_parameters(&req, &patch).unwrap();
    assert_eq!(receipt.status, ApplicationStatus::CommonOnly);
    assert_eq!(reference.audio.samples, fallback.audio.samples);
    assert_eq!(
        reference.audio.samples,
        engine.synthesize(&req).unwrap().audio.samples
    );
    assert_eq!(engine.parameter_cache_epoch(), Some(epoch));
}

#[test]
fn buffered_and_streaming_protocols_report_their_own_pcm_clocks() {
    use omnivox_tts::helper_protocol::{
        parameters, read_frame, write_frame, HelperRequest, HelperRequestBody as Request,
        HelperResponse, HelperResponseBody as Response, HelperSynthesisSettings,
    };
    use std::io::BufReader;
    use std::process::{Command, Stdio};

    for (version, wideband, rate, channels) in [
        (4, false, 44_100, 2),
        (5, false, 11_025, 1),
        (6, true, 22_050, 1),
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_omnivox-clarus-helper"));
        if wideband {
            command.arg("--wideband");
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.as_mut().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let common = |id, body| HelperRequest::with_version(version, id, body);
        write_frame(
            input,
            &common(
                1,
                Request::Hello {
                    supported_protocol_versions: vec![version],
                },
            ),
        )
        .unwrap();
        let hello: HelperResponse = read_frame(&mut output).unwrap().unwrap();
        assert!(
            matches!(hello.body, Response::Hello { selected_protocol_version, .. } if selected_protocol_version == version)
        );
        let text = String::from("Six fresh fish.");
        let anchors = vec![RequestedAnchor::new(
            "end",
            text.len() as u32,
            AnchorAffinity::Before,
        )];
        let settings = HelperSynthesisSettings {
            voice_id: Some("en-us:adult-male-1".into()),
            rate: 0.66,
            volume: 1.,
            pitch: 1.,
            pitch_range: None,
            stress: None,
            richness: None,
        };
        let format = if version == parameters::PROTOCOL_VERSION {
            let request = parameters::Request {
                protocol_version: version,
                request_id: 2,
                body: parameters::RequestBody::Synthesize {
                    text,
                    settings,
                    anchors,
                    voice_parameters: None,
                },
            };
            write_frame(input, &request).unwrap();
            let start: parameters::Response = read_frame(&mut output).unwrap().unwrap();
            let parameters::ResponseBody::SynthesisStarted { format, .. } = start.body else {
                panic!("missing helper 6 start")
            };
            format
        } else {
            write_frame(
                input,
                &common(
                    2,
                    Request::Synthesize {
                        text,
                        settings,
                        anchors: Some(anchors),
                    },
                ),
            )
            .unwrap();
            let start: HelperResponse = read_frame(&mut output).unwrap().unwrap();
            let Response::SynthesisStarted { format, .. } = start.body else {
                panic!("missing synthesis start")
            };
            format
        };
        assert_eq!((format.sample_rate, format.channels), (rate, channels));
        let mut frames = 0;
        let mut end = None;
        loop {
            let response: HelperResponse = read_frame(&mut output).unwrap().unwrap();
            assert_eq!(response.protocol_version, version);
            match response.body {
                Response::AudioChunk { chunk } => {
                    frames += chunk.decode_samples().unwrap().len() as u64 / u64::from(channels);
                }
                Response::Markers { markers } => end = Some(markers.last().unwrap().frame_offset),
                Response::SynthesisCompleted { frame_count } => {
                    assert!(frames > 0);
                    assert_eq!(frame_count, frames);
                    assert_eq!(end, Some(frames));
                    break;
                }
                other => panic!("unexpected response {other:?}"),
            }
        }
        write_frame(input, &common(3, Request::Shutdown)).unwrap();
        assert!(child.wait().unwrap().success());
    }
}
