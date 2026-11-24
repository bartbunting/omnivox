use super::*;
use omnivox_tts::control::*;
use omnivox_tts::VoiceQuality;
use serde::Deserialize;

#[derive(Deserialize)]
pub(super) struct PlatformVoice {
    id: String,
    name: String,
    language: String,
    quality: VoiceQuality,
    gender: Option<VoiceGender>,
}

pub(super) fn engine() -> EngineDescriptor {
    EngineDescriptor {
        id: ENGINE.into(),
        display_name: "iPhone speech".into(),
        version: None,
        availability: Availability::Unavailable {
            reason: "No installed speech voices".into(),
        },
        health: EngineHealth::Healthy,
        voices: Vec::new(),
        default_voice_id: None,
        espeak_variants: Vec::new(),
        capabilities: EngineCapabilities {
            acss: AcssCapabilities {
                rate: true,
                average_pitch: true,
                volume: true,
                ..Default::default()
            },
            audio_output: AudioOutputMode::BufferedPcm,
            cancellation: CancellationSupport::PlaybackOnly,
            concurrency: ConcurrencyModel::Serialized,
            markers: Default::default(),
            language_switching: true,
            text_repertoire: TextRepertoire::Unicode,
            post_synthesis_dimensions: vec![
                PostSynthesisDimension::Gain,
                PostSynthesisDimension::LowPass,
                PostSynthesisDimension::HighPass,
                PostSynthesisDimension::Pan,
                PostSynthesisDimension::Chorus,
                PostSynthesisDimension::Reverb,
                PostSynthesisDimension::Echo,
            ],
            native_extensions: Vec::new(),
        },
    }
}

pub(super) fn envelope(id: Option<u64>, response: ControlResponse) -> String {
    let record = |response| ControlResponseEnvelope {
        protocol_version: CONTROL_PROTOCOL_VERSION,
        request_id: id,
        response,
    };
    format_control_event(&record(response)).unwrap_or_else(|_| {
        format_control_event(&record(ControlResponse::Error {
            code: ControlErrorCode::PayloadTooLarge,
            message: "Response exceeds the control record limit".into(),
        }))
        .expect("bounded error record")
    })
}

pub(super) fn error(id: Option<u64>, code: ControlErrorCode, reason: &str) -> Output {
    Output::Reply {
        line: envelope(
            id,
            ControlResponse::Error {
                code,
                message: reason.into(),
            },
        ),
    }
}

impl Worker {
    pub(super) fn set_voices(&mut self, rows: Vec<PlatformVoice>, preferred: &str) {
        let mut voices: Vec<_> = rows
            .into_iter()
            .filter(|r| !r.id.is_empty())
            .map(|r| VoiceDescriptor {
                id: PhysicalVoiceId::new(ENGINE, r.id),
                display_name: r.name,
                language: (!r.language.is_empty()).then(|| r.language.replace('_', "-")),
                quality: r.quality,
                gender: r.gender,
                availability: Availability::Available,
            })
            .collect();
        voices.sort_by(|a, b| a.id.cmp(&b.id));
        voices.dedup_by(|a, b| a.id == b.id);
        let default = voices
            .iter()
            .find(|v| v.id.voice_id == preferred)
            .or(voices.first())
            .map(|v| v.id.voice_id.clone());
        if self.inventory_generation > 0
            && voices == self.engine.voices
            && default == self.engine.default_voice_id
        {
            return;
        }
        let engine = Arc::make_mut(&mut self.engine);
        engine.availability = if voices.is_empty() {
            Availability::Unavailable {
                reason: "No installed speech voices".into(),
            }
        } else {
            Availability::Available
        };
        engine.voices = voices;
        engine.default_voice_id = default;
        self.inventory_generation += 1;
        self.refresh_voice_bindings();
    }

    pub(super) fn refresh_voice_bindings(&mut self) {
        let snapshot = self.health.snapshot(0, vec![self.engine.as_ref().clone()]);
        self.binding_health_generation = snapshot.generation;
        let policy = self
            .policy
            .effective_fallback_policy(self.logical.fallback_policy());
        let projected = self.policy.project_inventory(snapshot.engines);
        Arc::make_mut(&mut self.logical).resolve_and_store_with_policy(&projected, &policy);
        self.measure_route_snapshot();
    }

    fn measure_route_snapshot(&mut self) {
        // Charge held generations to the queue. Measure on inventory or registry
        // changes so that keystroke admissions only take shared references.
        self.route_snapshot_bytes = serde_json::to_vec(&(
            self.engine.as_ref(),
            self.logical.registered_definitions(),
            self.logical.definitions(),
            self.logical.bindings(),
            self.logical.fallback_policy(),
        ))
        .map_or(usize::MAX, |bytes| bytes.len().saturating_mul(2));
    }

    pub(super) fn control(&mut self, arg: &str) -> Output {
        let request = match decode_request(arg) {
            Ok(r) => r,
            Err(e) => return error(None, e.code(), "Invalid control request"),
        };
        let request_id = request.request_id;
        let id = Some(request_id);
        if request.protocol_version != CONTROL_PROTOCOL_VERSION {
            return error(
                id,
                ControlErrorCode::UnsupportedVersion,
                "Supported control version is 1",
            );
        }
        let response = match request.request {
            ControlRequest::Capabilities => ControlResponse::Capabilities {
                server_version: env!("CARGO_PKG_VERSION").into(),
                supported_protocol_versions: vec![1],
                features: [
                    "control_v1",
                    "engine_inventory",
                    "engine_recovery_probe",
                    "engine_parameter_catalogue_v1",
                    "engine_voice_parameters_v1",
                    "exact_voice_preview",
                    "voice_chain_preview_v1",
                    "voice_choice_tuning_v1",
                    "logical_voice_registration",
                    "logical_voice_routing",
                    "logical_voice_language_routing",
                    "text_repertoire_routing_v1",
                    "presentation_tone_v1",
                    "presentation_tone_v2",
                    "presentation_tone_v3",
                    "rich_tones_v1",
                    "rich_tones_v2",
                    "palette_letter_v1",
                    "post_synthesis_effects_v1",
                    "presentation_timeline_v1",
                    "presentation_timeline_v2",
                    "presentation_timeline_v3",
                    "presentation_timeline_v4",
                    "presentation_timeline_v5",
                    "presentation_timeline_v6",
                    "presentation_timeline_v7",
                    "punctuation_profiles_v1",
                    "relative_rate_v1",
                    "runtime_routing_policy",
                    "playback_marker_events_v1",
                    "playback_marker_events_v2",
                    "playback_marker_events_v3",
                    "playback_marker_events_v4",
                    "stable_voice_ids",
                    "tracked_playback_completion",
                ]
                .map(String::from)
                .into(),
                deprecated_commands: vec![],
            },
            ControlRequest::GetPunctuationProfilesV1 => ControlResponse::PunctuationProfilesV1 {
                profiles: PunctuationProfileDescriptor::catalogue(&self.state.punctuation_tables),
            },
            ControlRequest::SetPunctuationProfileV1 { profile } => {
                ControlResponse::select_punctuation(&mut self.state, profile)
            }
            ControlRequest::GetEngineParametersV1(query) => {
                use omnivox_tts::engine_parameters::{
                    unavailable, validate_query, CatalogueUnavailable,
                };
                if request.request_id == 0 {
                    return error(
                        id,
                        ControlErrorCode::InvalidConfiguration,
                        "Parameter queries need a positive request ID",
                    );
                }
                if let Err(why) = validate_query(&query) {
                    return error(id, ControlErrorCode::InvalidConfiguration, &why.to_string());
                }
                let result = if query.engine_id != ENGINE
                    || self.engine.voices.is_empty()
                    || self.engine_disabled()
                {
                    unavailable(
                        CatalogueUnavailable::EngineUnavailable,
                        "Engine is absent or disabled",
                    )
                } else if query.voice_id.as_ref().is_some_and(|wanted| {
                    !self.engine.voices.iter().any(|v| &v.id.voice_id == wanted)
                }) {
                    unavailable(
                        CatalogueUnavailable::VoiceUnavailable,
                        "Voice is absent from the current inventory",
                    )
                } else if query.expected_catalogue_revision.is_some() {
                    return error(
                        id,
                        ControlErrorCode::StaleGeneration,
                        "There is no current iOS native parameter catalogue",
                    );
                } else {
                    unavailable(
                        CatalogueUnavailable::NotDescribed,
                        "Use the common rate, pitch and volume controls for this voice",
                    )
                };
                ControlResponse::EngineParametersV1 {
                    engine_id: query.engine_id,
                    result,
                }
            }
            ControlRequest::RequestEngineRecoveryProbe { engine_id } => {
                if engine_id != ENGINE || self.engine_disabled() || self.engine.voices.is_empty() {
                    return error(
                        id,
                        ControlErrorCode::InvalidConfiguration,
                        "Engine is unknown, absent or disabled",
                    );
                }
                if let Err(reason) = self.health.request_probe(ENGINE) {
                    return error(id, ControlErrorCode::InvalidConfiguration, &reason);
                }
                self.refresh_voice_bindings();
                ControlResponse::EngineRecoveryProbeRequested {
                    engine_id,
                    inventory_generation: self.policy.inventory_generation(
                        self.inventory_generation
                            .saturating_add(self.binding_health_generation),
                    ),
                }
            }
            ControlRequest::Inventory
            | ControlRequest::SetRoutingPolicy { .. }
            | ControlRequest::RegisterLogicalVoices { .. }
            | ControlRequest::RegisterLogicalVoicesV2(_)
            | ControlRequest::RegisterLogicalVoicesV3(_) => {
                let snapshot = self.health.snapshot(
                    self.inventory_generation,
                    vec![self.engine.as_ref().clone()],
                );
                let runtime = self
                    .health
                    .statuses(&snapshot.engines, &self.policy.policy().disabled_engine_ids);
                let generation = self.logical.generation();
                let policy_generation = self.policy.generation();
                let response = process_control_request_with_parameters(
                    arg,
                    env!("CARGO_PKG_VERSION"),
                    snapshot.generation,
                    ENGINE,
                    &snapshot.engines,
                    &runtime,
                    Arc::make_mut(&mut self.logical),
                    &mut self.policy,
                    None,
                    &[
                        omnivox_tts::engine_voice_choices::ParameterKnowledge::Unavailable {
                            engine_id: ENGINE,
                        },
                    ],
                )
                .response;
                if self.logical.generation() != generation
                    || self.policy.generation() != policy_generation
                {
                    self.measure_route_snapshot();
                }
                response
            }
            ControlRequest::ExplainVoiceParametersV1(request_data) => {
                return self.explain(request.request_id, request_data)
            }
            ControlRequest::PreviewVoiceV2(draft) => {
                return self.preview(
                    request.request_id,
                    crate::presentation::preview::Draft::Common(draft),
                )
            }
            ControlRequest::PreviewVoiceV3(draft) => {
                return self.preview(
                    request.request_id,
                    crate::presentation::preview::Draft::Native(draft),
                )
            }
            ControlRequest::PreviewVoice(request) => {
                return self.legacy_preview(request_id, request, None);
            }
            ControlRequest::Preview {
                text,
                selector,
                language,
                acss,
                rate_offset,
                effects,
            } => {
                let draft = VoicePreviewRequest {
                    text,
                    preferences: vec![selector.clone()],
                    language,
                    acss,
                    rate_offset,
                    effects,
                    fallback_policy: VoicePreviewPolicy {
                        preferred_engines: vec![],
                        allow_same_language_on_requested_engine: false,
                        global_default: None,
                        fallback_engines: vec![],
                    },
                    disabled_engine_ids: vec![],
                    expected_base_rate: None,
                };
                return self.legacy_preview(request_id, draft, Some(selector));
            }
            _ => {
                return error(
                    id,
                    ControlErrorCode::UnsupportedOperation,
                    "Operation unavailable on this worker",
                )
            }
        };
        Output::Reply {
            line: envelope(id, response),
        }
    }
}
