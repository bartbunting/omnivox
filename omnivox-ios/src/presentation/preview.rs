//! A private draft uses the same voice composition and audio renderer as a reading.
use super::*;
use omnivox_tts::{
    contracts::FallbackPolicy,
    control::{ControlErrorCode, PreviewStatus},
    playback_observations::{VoiceObservation, VoiceObservations},
    resolver::{resolve_voice_for_text, ResolutionReason},
    voice_preview_v2::{VoicePreviewRequestV2, VoicePreviewResponseV2},
    voice_preview_v3::NativeAudioChoiceIdentity,
};

pub(crate) struct Preview {
    id: u64,
    base_rate: f32,
    disabled: Vec<String>,
    observed: Option<VoiceObservation>,
    playback: VoiceObservations,
}

impl Preview {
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
        .unwrap_or_else(|error| {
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

impl Worker {
    pub(crate) fn preview(&mut self, id: u64, request: VoicePreviewRequestV2) -> Output {
        let rate = self.state.speech_rate;
        let invalid = |why: &str| {
            crate::control::error(Some(id), ControlErrorCode::InvalidConfiguration, why)
        };
        let selected = match request.validate(rate) {
            Ok(index) => index,
            Err(why) => return invalid(&why),
        };
        let mut disabled = request.disabled_engine_ids;
        for engine in &self.policy.policy().disabled_engine_ids {
            if !disabled.contains(engine) {
                disabled.push(engine.clone());
            }
        }
        if let Err(why) = VoicePreviewResponseV2::validate_metadata_budget(rate, &disabled) {
            return invalid(&why);
        }
        let mut preview = Preview {
            id,
            base_rate: rate,
            disabled,
            observed: None,
            playback: Default::default(),
        };
        if preview.disabled.iter().any(|engine| engine == ENGINE) {
            return preview.failed("The iPhone speech engine is disabled for this preview");
        }
        let definition = request.voice.definition();
        let mut projected = definition.legacy_projection();
        let policy = if let Some(index) = selected {
            projected.preferences = vec![definition.choices[index].selector.clone()];
            FallbackPolicy::default()
        } else {
            request.fallback_policy.into()
        };
        let Ok(mut resolution) = resolve_voice_for_text(
            std::slice::from_ref(&self.engine),
            &projected,
            &policy,
            &request.text,
        ) else {
            return preview.failed("No available voice matched this preview");
        };
        if let Some(index) = selected {
            if resolution.reason != ResolutionReason::Preferred {
                return preview.failed("The selected preview choice is unavailable");
            }
            if index > 0 {
                resolution.reason = ResolutionReason::ExplicitAlternative {
                    preference_index: index,
                };
            }
        }
        let span = LayeredSpeechSpan {
            id: 1,
            text: request.text,
            logical_voice_id: definition.id.clone(),
            context: request.context,
            placement: request.placement,
        };
        // This generation belongs only to the draft. The live registry and its
        // admission watermark never see preview IDs.
        let generation = 1;
        let Some(voice) = LayeredVoice::resolve(
            &definition,
            &resolution,
            &span,
            rate,
            generation,
            VOICE_CHOICE_EVENT_PROTOCOL_VERSION,
            &self.engine.capabilities,
        ) else {
            return preview.failed("Could not prepare the selected preview voice");
        };
        let identity = NativeAudioChoiceIdentity::from_parts(voice.receipt.choice.clone(), None);
        match preview.playback.prepare(identity) {
            Ok(source) => preview.observed = Some(source),
            Err(why) => return invalid(&why),
        }
        let document = PresentationTimelineV4 {
            protocol_version: 4,
            generation,
            dispatch_id: id,
            registry_generation: generation,
            delivery_policy: PresentationDeliveryPolicy::Ordered,
            replacement_key: None,
            spans: vec![MixedSpeechSpan::Layered(span)],
            actions: Vec::new(),
        };
        let Some((mut plan, bytes)) = self.admit_timeline(
            document.into(),
            false,
            Some(SpanVoice::Layered(Box::new(voice))),
        ) else {
            return preview.failed("Could not admit the preview");
        };
        // Count retained request metadata as well as the frozen audio plan.
        let metadata = preview
            .disabled
            .iter()
            .map(|s| s.len() + std::mem::size_of::<String>())
            .sum::<usize>();
        plan.preview = Some(Box::new(preview));
        self.timelines.ready = Some(Box::new(plan));
        Output::Preview {
            bytes: bytes + metadata,
        }
    }
}
