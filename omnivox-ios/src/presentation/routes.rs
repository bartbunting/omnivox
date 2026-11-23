//! Bind the admitted routes to installed platform voices before asking for PCM.
use super::*;
use crate::EngineDescriptor;
use omnivox_tts::{
    contracts::FallbackPolicy,
    logical_voices::LogicalVoiceRegistry,
    resolver::{exclude_failed_route, resolve_voice_for_text, MAX_RUNTIME_SYNTHESIS_ATTEMPTS},
    TtsError,
};
use std::borrow::Cow;

pub(super) struct VoiceEnvironment<'a> {
    pub engine: &'a EngineDescriptor,
    pub generation: u64,
}

pub(super) struct FrozenRoutes {
    engine: Arc<EngineDescriptor>,
    registry: Arc<LogicalVoiceRegistry>,
    pub fallback: FallbackPolicy,
    pub draft: Option<(RegisteredVoiceDefinition, Option<usize>)>,
}

impl FrozenRoutes {
    pub(super) fn new(worker: &Worker) -> Self {
        Self {
            engine: worker.engine.clone(),
            registry: worker.logical.clone(),
            fallback: worker
                .policy
                .effective_fallback_policy(worker.logical.fallback_policy()),
            draft: None,
        }
    }

    fn legacy_alternative(
        &self,
        engine: &EngineDescriptor,
        span: &PresentationSpeechSpan,
    ) -> Option<String> {
        if let Some(definition) = span
            .logical_voice_id
            .as_ref()
            .and_then(|id| self.registry.definitions().iter().find(|d| &d.id == id))
        {
            return resolve_voice_for_text(
                std::slice::from_ref(engine),
                definition,
                &self.fallback,
                &span.text,
            )
            .ok()
            .map(|r| r.realized.voice_id);
        }
        let default = engine.voice(engine.default_voice_id.as_ref()?)?;
        default
            .availability
            .is_available()
            .then_some(default.id.voice_id)
    }

    fn layered_alternative(
        &self,
        context: VoiceEnvironment<'_>,
        span: &LayeredSpeechSpan,
        rate: f32,
        marker_version: u32,
    ) -> Option<Box<LayeredVoice>> {
        let (member, selected) = if let Some((member, selected)) = &self.draft {
            (member, *selected)
        } else {
            let member =
                self.registry
                    .registered_definitions()
                    .iter()
                    .find(|member| match member {
                        RegisteredVoiceDefinition::Layered(d) => d.id == span.logical_voice_id,
                        RegisteredVoiceDefinition::EngineLayered(d) => {
                            d.id == span.logical_voice_id
                        }
                        RegisteredVoiceDefinition::Legacy(_) => false,
                    })?;
            (member, None)
        };
        let (definition, common) = match member {
            RegisteredVoiceDefinition::Layered(d) => (VoiceDefinition::Common(d), Cow::Borrowed(d)),
            RegisteredVoiceDefinition::EngineLayered(d) => (
                VoiceDefinition::Native(d),
                Cow::Owned(d.common_projection()),
            ),
            RegisteredVoiceDefinition::Legacy(_) => return None,
        };
        let resolution = preview::resolve_draft(
            context.engine,
            &common,
            selected,
            self.fallback.clone(),
            &span.text,
        )
        .ok()?;
        let policy = if self.draft.is_some() {
            UnavailablePolicy::Require
        } else {
            UnavailablePolicy::CommonOnly
        };
        context
            .compose_voice(definition, &resolution, span, rate, marker_version, policy)
            .map(Box::new)
    }
}

impl Presentation {
    /// The platform retains each successful engine/voice handle for this run.
    /// Subsequent rendering and output failures cannot replay an admitted span.
    pub(crate) fn bind_voices(
        &mut self,
        mut audition: Option<&mut preview::Preview>,
        mut acquire: impl FnMut(&str, &str) -> bool,
    ) -> Option<()> {
        let doc = self.document.as_ref()?;
        let routes = self.routes.take()?;
        let mut inventory = routes.engine.clone();
        let mut checked = HashMap::new();
        for (index, voice) in self.voices.iter_mut().enumerate() {
            let mut acquired = false;
            for attempt in 1..=MAX_RUNTIME_SYNTHESIS_ATTEMPTS {
                let id = match &*voice {
                    SpanVoice::Legacy { voice, .. } => voice.as_deref(),
                    SpanVoice::Layered(v) => Some(v.receipt.choice.realized.voice_id.as_str()),
                };
                let Some(id) = id else { break };
                let known = checked.get(id).copied();
                let present = known.unwrap_or_else(|| {
                    let present = acquire(ENGINE, id);
                    checked.insert(id.to_owned(), present);
                    present
                });
                if present {
                    acquired = true;
                    if let (Some(preview), SpanVoice::Layered(realized)) =
                        (audition.as_deref_mut(), &*voice)
                    {
                        preview.observe(&realized.receipt).ok()?;
                    }
                    break;
                }
                if known.is_none() {
                    exclude_failed_route(
                        std::slice::from_mut(Arc::make_mut(&mut inventory)),
                        &PhysicalVoiceId::new(ENGINE, id),
                        &TtsError::VoiceNotFound("Voice is no longer installed".into()),
                    );
                }
                if attempt == MAX_RUNTIME_SYNTHESIS_ATTEMPTS {
                    break;
                }
                let replacement = match (&*voice, doc) {
                    (SpanVoice::Legacy { acss, effects, .. }, _) => {
                        let span = match doc {
                            Execution::Legacy(doc) => doc.spans.get(index)?,
                            Execution::Mixed(doc) => match doc.spans.get(index)? {
                                MixedSpeechSpan::Legacy(s) => s,
                                _ => return None,
                            },
                        };
                        routes
                            .legacy_alternative(&inventory, span)
                            .filter(|next| next != id)
                            .map(|v| SpanVoice::Legacy {
                                voice: Some(v),
                                acss: acss.clone(),
                                effects: effects.clone(),
                            })
                    }
                    (SpanVoice::Layered(v), Execution::Mixed(doc)) => {
                        let span = match doc.spans.get(index)? {
                            MixedSpeechSpan::Layered(s) | MixedSpeechSpan::EngineLayered(s) => s,
                            _ => return None,
                        };
                        let context = VoiceEnvironment {
                            engine: &inventory,
                            generation: v.receipt.registry_generation,
                        };
                        routes
                            .layered_alternative(
                                context,
                                span,
                                self.state.speech_rate,
                                self.marker_version,
                            )
                            .filter(|next| next.receipt.choice.realized.voice_id != id)
                            .map(SpanVoice::Layered)
                    }
                    _ => return None,
                };
                let Some(replacement) = replacement else {
                    break;
                };
                *voice = replacement;
            }
            if !acquired {
                self.missing_voices.insert(index);
            }
        }
        Some(())
    }
}
