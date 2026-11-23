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
                language: Some(r.language),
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
        let policy = self
            .policy
            .effective_fallback_policy(self.logical.fallback_policy());
        Arc::make_mut(&mut self.logical)
            .resolve_and_store_with_policy(std::slice::from_ref(engine), &policy);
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
        let id = Some(request.request_id);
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
                    "engine_parameter_catalogue_v1",
                    "exact_voice_preview",
                    "logical_voice_registration",
                    "logical_voice_routing",
                    "presentation_tone_v1",
                    "presentation_timeline_v1",
                    "presentation_timeline_v2",
                    "presentation_timeline_v3",
                    "punctuation_profiles_v1",
                    "relative_rate_v1",
                    "playback_marker_events_v1",
                    "playback_marker_events_v2",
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
                    || self
                        .policy
                        .policy()
                        .disabled_engine_ids
                        .contains(&query.engine_id)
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
            ControlRequest::Inventory
            | ControlRequest::RegisterLogicalVoices { .. }
            | ControlRequest::RegisterLogicalVoicesV2(_)
            | ControlRequest::RegisterLogicalVoicesV3(_) => {
                let runtime = EngineRuntimeStatus {
                    engine_id: ENGINE.into(),
                    circuit: EngineCircuitStatus::Closed,
                    last_failure: None,
                    cooldown_remaining_ms: None,
                    disabled_by_policy: self
                        .policy
                        .policy()
                        .disabled_engine_ids
                        .iter()
                        .any(|id| id == ENGINE),
                };
                let generation = self.logical.generation();
                let response = process_control_request_with_parameters(
                    arg,
                    env!("CARGO_PKG_VERSION"),
                    self.inventory_generation,
                    ENGINE,
                    std::slice::from_ref(self.engine.as_ref()),
                    &[runtime],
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
                if self.logical.generation() != generation {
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
            ControlRequest::Preview {
                text,
                selector,
                language,
                acss,
                rate_offset,
                effects,
            } => {
                if text.trim().is_empty()
                    || text.len() > MAX_PREVIEW_TEXT_BYTES
                    || rate_offset.is_some_and(|v| !(-20..=20).contains(&v) || acss.rate.is_some())
                {
                    return error(
                        id,
                        ControlErrorCode::InvalidConfiguration,
                        "Invalid preview text or rate",
                    );
                }
                let voice = match &selector {
                    VoiceSelector::Exact(physical) if physical.engine_id == ENGINE => {
                        self.engine.voice(&physical.voice_id)
                    }
                    VoiceSelector::EngineDefault { engine_id } if engine_id == ENGINE => self
                        .engine
                        .default_voice_id
                        .as_ref()
                        .and_then(|v| self.engine.voice(v)),
                    VoiceSelector::Properties {
                        engine_id,
                        language: preferred,
                        gender,
                    } if engine_id.as_deref().is_none_or(|v| v == ENGINE) => self
                        .engine
                        .voices
                        .iter()
                        .find(|v| {
                            let wanted = preferred.as_ref().or(language.as_ref());
                            wanted.is_none_or(|l| {
                                v.language.as_ref().is_some_and(|c| {
                                    c.eq_ignore_ascii_case(l)
                                        || c.split('-')
                                            .next()
                                            .zip(l.split('-').next())
                                            .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
                                })
                            }) && gender.is_none_or(|g| v.gender == Some(g))
                        })
                        .cloned(),
                    _ => None,
                };
                let style = acss.degrade_for(&self.engine.capabilities.acss);
                let effects = effects.degrade_for(&[]);
                let terminal = |status: PreviewStatus| {
                    envelope(
                        id,
                        ControlResponse::PreviewCompleted {
                            realized: if status == PreviewStatus::Completed {
                                voice.as_ref().map(|v| v.id.clone())
                            } else {
                                None
                            },
                            requested: selector.clone(),
                            degraded_acss: style.omitted.clone(),
                            degraded_effects: effects.omitted.clone(),
                            message: (status == PreviewStatus::Failed)
                                .then(|| "Selected voice could not play the preview".into()),
                            status,
                        },
                    )
                };
                let Some(selected) = voice.as_ref() else {
                    return Output::Reply {
                        line: terminal(PreviewStatus::Failed),
                    };
                };
                let mut settings = synthesis_settings(&self.state, &selected.id.voice_id);
                if let Some(offset) = rate_offset {
                    settings.rate = apply_rate_offset(settings.rate, offset);
                }
                settings.apply_normalized_acss(&style.style);
                return Output::Batch {
                    items: vec![self.speech(text, &settings)],
                    receipts: Some(Receipts {
                        completed: terminal(PreviewStatus::Completed),
                        failed: terminal(PreviewStatus::Failed),
                        cancelled: terminal(PreviewStatus::Cancelled),
                    }),
                };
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
