//! A private draft uses the same voice composition and audio renderer as a reading.
use super::*;
use omnivox_tts::{
    contracts::FallbackPolicy,
    contracts::VoiceSelector,
    control::{
        ChoiceFallbackPolicy, ControlErrorCode, ControlResponse, PreviewStatus, VoicePreviewRequest,
    },
    playback_observations::{PreviewAudioEvidence, VoiceObservation, VoiceObservations},
    resolver::resolve_voice_for_text,
    voice_choices::{SharedAcss, SharedEffects, SharedVoiceStyle, VoiceChoice},
    voice_preview_v2::{
        PrivatePreviewVoice, VoicePreviewRequestV2, VoicePreviewResponseV2, VoicePreviewSelection,
    },
    voice_preview_v3::{NativeAudioChoiceIdentity, VoicePreviewRequestV3, VoicePreviewResponseV3},
};

pub(crate) enum Draft {
    Common(VoicePreviewRequestV2),
    Native(VoicePreviewRequestV3),
}

pub(super) enum DraftVoice {
    Common(LayeredVoiceDefinition),
    Native(EngineLayeredVoiceDefinition),
}

pub(crate) struct Preview {
    reply: PreviewReply,
    id: u64,
    base_rate: f32,
    disabled: Vec<String>,
    observed: Option<VoiceObservation>,
    playback: VoiceObservations,
}

enum PreviewReply {
    Individual(VoiceSelector),
    Complete,
    Common,
    Native,
}

impl Preview {
    pub(super) fn observe(&mut self, receipt: &VoiceChoiceApplied) -> Result<(), String> {
        let identity = NativeAudioChoiceIdentity::from_parts(
            receipt.choice.clone(),
            receipt.native_application.clone().flatten().map(|v| *v),
        );
        self.observed = Some(self.playback.prepare(identity)?);
        Ok(())
    }

    pub(crate) fn accepted(&mut self) {
        if let Some(source) = &self.observed {
            self.playback.accept(source);
        }
    }

    pub(crate) fn started(&self) {
        if let Some(source) = &self.observed {
            source.first_frame();
        }
    }

    pub(crate) fn finish(self, status: PreviewStatus, message: Option<String>) -> String {
        let record = match self.reply {
            PreviewReply::Native => {
                let observed = self.playback.native_snapshot();
                VoicePreviewResponseV3 {
                    status,
                    accepted_audio: observed.accepted.into_iter().map(Into::into).collect(),
                    accepted_audio_truncated: observed.truncated,
                    last_started: observed.last_started,
                    message,
                    base_rate: self.base_rate,
                    effective_disabled_engine_ids: self.disabled,
                }
                .bounded_event(self.id)
            }
            PreviewReply::Common => {
                let observed = self.playback.snapshot();
                VoicePreviewResponseV2 {
                    status,
                    accepted_audio: observed.accepted.into_iter().map(Into::into).collect(),
                    accepted_audio_truncated: observed.truncated,
                    last_started: observed.last_started,
                    message,
                    base_rate: self.base_rate,
                    effective_disabled_engine_ids: self.disabled,
                }
                .bounded_event(self.id)
            }
            other => {
                let snapshot = self.playback.snapshot();
                let mut evidence = PreviewAudioEvidence::default();
                for (choice, _) in &snapshot.accepted {
                    evidence.record(
                        &choice.realized,
                        &choice.degraded_acss,
                        &choice.degraded_effects,
                    );
                }
                let realized = snapshot
                    .last_started
                    .map(|c| c.realized)
                    .or_else(|| evidence.realizations.last().cloned());
                return crate::control::envelope(
                    Some(self.id),
                    match other {
                        PreviewReply::Individual(requested) => ControlResponse::PreviewCompleted {
                            status,
                            requested,
                            realized,
                            message,
                            degraded_acss: evidence.degraded_acss,
                            degraded_effects: evidence.degraded_effects,
                        },
                        _ => ControlResponse::PreviewVoiceCompleted {
                            status,
                            realized,
                            message,
                            realizations: evidence.realizations,
                            realizations_truncated: evidence.truncated || snapshot.truncated,
                            degraded_acss: evidence.degraded_acss,
                            degraded_effects: evidence.degraded_effects,
                            base_rate: self.base_rate,
                            effective_disabled_engine_ids: self.disabled,
                        },
                    },
                );
            }
        };
        record.unwrap_or_else(|error| {
            crate::control::envelope(
                Some(self.id),
                omnivox_tts::control::ControlResponse::Error {
                    code: error.code(),
                    message: "Could not encode preview completion".into(),
                },
            )
        })
    }

    fn failed(self, message: &str) -> Output {
        Output::Reply {
            line: self.finish(PreviewStatus::Failed, Some(message.into())),
        }
    }
}

pub(super) fn resolve_draft(
    engine: &crate::EngineDescriptor,
    definition: &LayeredVoiceDefinition,
    selected: Option<usize>,
    policy: FallbackPolicy,
    text: &str,
) -> Result<VoiceResolution, &'static str> {
    let mut projected = definition.legacy_projection();
    let policy = if let Some(index) = selected {
        projected.preferences = vec![definition.choices[index].selector.clone()];
        FallbackPolicy::default()
    } else {
        policy
    };
    let resolution =
        resolve_voice_for_text(std::slice::from_ref(engine), &projected, &policy, text)
            .map_err(|_| "No available voice matched this preview")?;
    omnivox_tts::voice_preview_v2::qualify_preview_resolution(resolution, selected)
}

impl Worker {
    pub(crate) fn explain(
        &self,
        id: u64,
        request: omnivox_tts::voice_explanation::ExplanationRequest,
    ) -> Output {
        use omnivox_tts::control::ControlResponse;
        use omnivox_tts::helper_protocol::parameters::ExplanationUnavailable;
        use omnivox_tts::voice_explanation::{ExplanationResponse, ExplanationResult};
        let rate = self.state.speech_rate;
        let invalid = |reason: &str| {
            crate::control::error(Some(id), ControlErrorCode::InvalidConfiguration, reason)
        };
        if id == 0 {
            return invalid("Explanations need a positive request ID");
        }
        if let Err(reason) = request.source.validate(rate) {
            return invalid(&reason);
        }
        let (reason, message) = if let Some(input) = request.source.preview_inputs() {
            let Ok(Some(index)) = input.validate(rate) else {
                return invalid("Select a voice choice to explain");
            };
            let definition = input.voice.definition().common_projection();
            let disabled = input
                .disabled_engine_ids
                .iter()
                .chain(&self.policy.policy().disabled_engine_ids)
                .any(|engine| engine == ENGINE);
            if disabled
                || resolve_draft(
                    &self.engine,
                    &definition,
                    Some(index),
                    input.fallback_policy.into(),
                    "",
                )
                .is_err()
            {
                (
                    ExplanationUnavailable::VoiceUnavailable,
                    "The selected voice is unavailable",
                )
            } else {
                (
                    ExplanationUnavailable::NativeUnavailable,
                    "This iOS voice exposes common speech controls",
                )
            }
        } else {
            (
                ExplanationUnavailable::PlanExpired,
                "There is no applied native plan on this connection",
            )
        };
        Output::Reply {
            line: crate::control::envelope(
                Some(id),
                ControlResponse::VoiceParametersExplainedV1(ExplanationResponse {
                    result: ExplanationResult::Unavailable {
                        reason,
                        message: message.into(),
                    },
                }),
            ),
        }
    }

    pub(crate) fn preview(&mut self, id: u64, request: Draft) -> Output {
        let reply = match request {
            Draft::Native(_) => PreviewReply::Native,
            Draft::Common(_) => PreviewReply::Common,
        };
        self.preview_with_reply(id, request, reply)
    }

    pub(crate) fn legacy_preview(
        &mut self,
        id: u64,
        request: VoicePreviewRequest,
        exact: Option<VoiceSelector>,
    ) -> Output {
        let acss = request.acss.clamped();
        let effects = request.effects.clamped();
        let policy = request.fallback_policy;
        let choices = request
            .preferences
            .into_iter()
            .enumerate()
            .map(|(index, selector)| VoiceChoice {
                id: format!("choice-{index}"),
                selector,
                adjustments: Default::default(),
            })
            .collect();
        let selection = if exact.is_some() {
            VoicePreviewSelection::Choice {
                choice_id: "choice-0".into(),
            }
        } else {
            VoicePreviewSelection::Automatic {}
        };
        let draft = VoicePreviewRequestV2 {
            text: request.text,
            context: Default::default(),
            placement: Default::default(),
            selection,
            voice: PrivatePreviewVoice {
                language: request.language,
                choices,
                shared: SharedVoiceStyle {
                    rate_offset: request.rate_offset,
                    acss: SharedAcss {
                        rate: acss.rate,
                        average_pitch: acss.average_pitch,
                        pitch_range: acss.pitch_range,
                        stress: acss.stress,
                        richness: acss.richness,
                        volume: acss.volume,
                    },
                    effects: SharedEffects {
                        gain: effects.gain,
                        low_pass: effects.low_pass,
                        high_pass: effects.high_pass,
                        pan: effects.pan,
                        reverb: effects.reverb,
                        echo: effects.echo,
                        chorus: effects.chorus,
                    },
                },
            },
            fallback_policy: ChoiceFallbackPolicy {
                preferred_engines: policy.preferred_engines,
                allow_same_language_on_requested_engine: policy
                    .allow_same_language_on_requested_engine,
                global_default: policy.global_default,
                fallback_engines: policy.fallback_engines,
            },
            disabled_engine_ids: request.disabled_engine_ids,
            expected_base_rate: request.expected_base_rate,
        };
        self.preview_with_reply(
            id,
            Draft::Common(draft),
            exact.map_or(PreviewReply::Complete, PreviewReply::Individual),
        )
    }

    fn preview_with_reply(&mut self, id: u64, request: Draft, reply: PreviewReply) -> Output {
        let rate = self.state.speech_rate;
        let invalid = |why: &str| {
            if let PreviewReply::Individual(selector) = &reply {
                return Output::Reply {
                    line: crate::control::envelope(
                        Some(id),
                        ControlResponse::PreviewCompleted {
                            status: PreviewStatus::Failed,
                            requested: selector.clone(),
                            realized: None,
                            degraded_acss: vec![],
                            degraded_effects: vec![],
                            message: Some(why.into()),
                        },
                    ),
                };
            }
            crate::control::error(Some(id), ControlErrorCode::InvalidConfiguration, why)
        };
        let selected = match &request {
            Draft::Common(d) => d.validate(rate),
            Draft::Native(d) => d.validate(rate),
        };
        let selected = match selected {
            Ok(index) => index,
            Err(why) => return invalid(&why),
        };
        let (voice, text, context, placement, fallback, mut disabled) = match request {
            Draft::Common(r) => (
                DraftVoice::Common(r.voice.definition()),
                r.text,
                r.context,
                r.placement,
                r.fallback_policy,
                r.disabled_engine_ids,
            ),
            Draft::Native(r) => (
                DraftVoice::Native(r.voice.definition()),
                r.text,
                r.context,
                r.placement,
                r.fallback_policy,
                r.disabled_engine_ids,
            ),
        };
        let native = matches!(voice, DraftVoice::Native(_));
        for engine in &self.policy.policy().disabled_engine_ids {
            if !disabled.contains(engine) {
                disabled.push(engine.clone());
            }
        }
        let budget = if native {
            VoicePreviewResponseV3::validate_metadata_budget(rate, &disabled)
        } else {
            VoicePreviewResponseV2::validate_metadata_budget(rate, &disabled)
        };
        if let Err(why) = budget {
            return invalid(&why);
        }
        let mut preview = Preview {
            reply,
            id,
            base_rate: rate,
            disabled,
            observed: None,
            playback: Default::default(),
        };
        if preview.disabled.iter().any(|engine| engine == ENGINE) {
            return preview.failed("The iPhone speech engine is disabled for this preview");
        }
        let definition = match &voice {
            DraftVoice::Common(def) => std::borrow::Cow::Borrowed(def),
            DraftVoice::Native(def) => std::borrow::Cow::Owned(def.common_projection()),
        };
        let fallback: FallbackPolicy = fallback.into();
        let resolution =
            match resolve_draft(&self.engine, &definition, selected, fallback.clone(), &text) {
                Ok(resolution) => resolution,
                Err(message) => return preview.failed(message),
            };
        let span = LayeredSpeechSpan {
            id: 1,
            text,
            logical_voice_id: definition.id.clone(),
            context,
            placement,
        };
        // This generation belongs only to the draft. The live registry and its
        // admission watermark never see preview IDs.
        let generation = 1;
        let def = match &voice {
            DraftVoice::Common(def) => VoiceDefinition::Common(def),
            DraftVoice::Native(def) => VoiceDefinition::Native(def),
        };
        let marker_version = if native {
            NATIVE_VOICE_EVENT_PROTOCOL_VERSION
        } else {
            VOICE_CHOICE_EVENT_PROTOCOL_VERSION
        };
        let Some(mut resolved) = self.voice_environment().compose_voice(
            def,
            &resolution,
            &span,
            rate,
            marker_version,
            UnavailablePolicy::Require,
        ) else {
            return preview
                .failed("The selected voice cannot apply the requested preview settings");
        };
        resolved.receipt.registry_generation = generation;
        if let Err(why) = preview.observe(&resolved.receipt) {
            return crate::control::error(Some(id), ControlErrorCode::InvalidConfiguration, &why);
        }
        let document = PresentationTimelineV4 {
            protocol_version: 4,
            generation,
            dispatch_id: id,
            registry_generation: generation,
            delivery_policy: PresentationDeliveryPolicy::Ordered,
            replacement_key: None,
            spans: vec![if native {
                MixedSpeechSpan::EngineLayered(span)
            } else {
                MixedSpeechSpan::Layered(span)
            }],
            actions: Vec::new(),
        };
        let Some((mut plan, bytes)) = self.admit_timeline(
            document.into(),
            false,
            Some(SpanVoice::Layered(Box::new(resolved))),
        ) else {
            return preview.failed("Could not admit the preview");
        };
        // Count retained request metadata as well as the frozen audio plan.
        let metadata = preview
            .disabled
            .iter()
            .map(|s| s.len() + std::mem::size_of::<String>())
            .sum::<usize>();
        let Some(routes) = &mut plan.routes else {
            return preview.failed("Missing voice routes");
        };
        routes.fallback = fallback;
        let definition = match voice {
            DraftVoice::Common(d) => RegisteredVoiceDefinition::Layered(d),
            DraftVoice::Native(d) => RegisteredVoiceDefinition::EngineLayered(d),
        };
        let draft_bytes =
            serde_json::to_vec(&definition).map_or(usize::MAX, |v| v.len().saturating_mul(2));
        routes.draft = Some((definition, selected));
        let Some(metadata) = metadata
            .checked_add(draft_bytes)
            .filter(|n| bytes.saturating_add(*n) <= 32 * 1024 * 1024)
        else {
            return preview.failed("Preview settings exceed the queue limit");
        };
        plan.preview = Some(Box::new(preview));
        self.timelines.ready = Some(Box::new(plan));
        Output::Preview {
            bytes: bytes + metadata,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use omnivox_tts::control::{
        decode_response, encode_request, ControlRequestEnvelope, ControlResponse,
    };
    use serde_json::{json, Value};

    fn control(worker: &mut Worker, request: Value) -> Output {
        let request: ControlRequestEnvelope = serde_json::from_value(request).unwrap();
        worker.control(&encode_request(&request).unwrap())
    }

    fn response(output: Output) -> ControlResponse {
        let Output::Reply { line } = output else {
            panic!("Expected an immediate control reply")
        };
        decode_response(line.strip_prefix("__OMNIVOX_CONTROL__ ").unwrap())
            .unwrap()
            .response
    }

    #[test]
    fn native_controls_use_common_audio_only_for_ordinary_speech() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../docs/protocol-fixtures/engine-voice-parameters.json"
        ))
        .unwrap();
        let messages = &fixture["messages"];
        let mut worker = Worker::new();
        worker.set_voices(
            serde_json::from_value(
                json!([{"id":"reed","name":"Reed","language":"en-US","quality":"compact"}]),
            )
            .unwrap(),
            "reed",
        );
        let mut registration = messages["registration"].clone();
        let role = &mut registration["definitions"][0]["definition"];
        let choice = &mut role["choices"][0];
        choice["selector"] = json!({"kind":"exact","engine_id":"ios","voice_id":"reed"});
        choice["native"]["engine_id"] = json!("ios");
        choice["native"]["schema_id"] = json!("ios.test.v1");
        let choices = role["choices"].clone();
        let reply = response(control(&mut worker, registration));
        let ControlResponse::LogicalVoicesRegisteredV3 { native_status, .. } = reply else {
            panic!("Registration failed: {reply:?}")
        };
        assert_eq!(
            serde_json::to_value(&native_status[0]).unwrap()["status"],
            "unavailable"
        );
        let mut timeline = messages["timeline"].clone();
        timeline["spans"].as_array_mut().unwrap().truncate(1);
        let wire = omnivox_tts::timeline_v5::encode_timeline_v5(
            &serde_json::from_value(timeline).unwrap(),
            false,
        )
        .unwrap();
        assert!(matches!(
            worker.record(&format!("emacsvox_timeline {wire}")),
            Some(Output::Timeline { .. })
        ));
        let mut plan = worker.timelines.ready.take().unwrap();
        let token = CancellationToken::new();
        plan.prepare(&AudioFileLoader::new(), None, &token).unwrap();
        let count = plan.chunks[0].voice.anchors.len();
        let positions: Vec<_> = (0..count)
            .map(|_| AnchorFrame {
                frame: 0,
                precision: 0,
            })
            .collect();
        plan.render(&[0.1; 400], 44100, 1, &positions, &token)
            .unwrap();
        let received = plan
            .events
            .iter()
            .find_map(|e| {
                let event =
                    omnivox_tts::marker_protocol::decode_marker_event(e.line.split_once(' ')?.1)
                        .ok()?;
                if let MarkerEvent::VoiceChoiceApplied(choice) = event.event {
                    Some(choice)
                } else {
                    None
                }
            })
            .unwrap();
        assert_eq!(received.choice.realized.voice_id, "reed");
        assert_eq!(
            received.native_application.unwrap().unwrap().status,
            omnivox_tts::native_synthesis::ApplicationStatus::CommonOnly
        );

        let mut preview = messages["preview"].clone();
        preview["voice"]["choices"] = choices.clone();
        preview
            .as_object_mut()
            .unwrap()
            .remove("expected_base_rate");
        let ControlResponse::PreviewVoiceCompletedV3(failed) =
            response(control(&mut worker, preview.clone()))
        else {
            panic!("Expected native preview failure")
        };
        assert_eq!(failed.status, PreviewStatus::Failed);
        assert!(failed.accepted_audio.is_empty() && failed.last_started.is_none());
        let mut explanation = messages["explain_request"].clone();
        explanation["source"]["voice"]["choices"] = choices;
        explanation["source"]["expected_base_rate"] = Value::Null;
        let result = serde_json::to_value(response(control(&mut worker, explanation))).unwrap();
        assert_eq!(result["result"]["reason"], "native_unavailable");
        let result = serde_json::to_value(response(control(
            &mut worker,
            messages["applied_query"].clone(),
        )))
        .unwrap();
        assert_eq!(result["result"]["reason"], "plan_expired");

        preview["voice"]["choices"][0]["native"] = Value::Null;
        assert!(matches!(
            control(&mut worker, preview),
            Output::Preview { .. }
        ));
        let mut preview = worker.timelines.ready.take().unwrap().preview.unwrap();
        preview.accepted();
        preview.started();
        let line = preview.finish(PreviewStatus::Completed, None);
        let ControlResponse::PreviewVoiceCompletedV3(completed) =
            decode_response(line.split_once(' ').unwrap().1)
                .unwrap()
                .response
        else {
            panic!("Expected native completion")
        };
        let started = completed.last_started.unwrap();
        assert_eq!(started.realized.voice_id, "reed");
        assert!(started.native_application.is_none());
    }
}
