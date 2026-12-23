//! Typed, voice-scoped controls. Catalogue and draft queries never load language data.
use super::settings::{Clarity, Settings};
use super::{Clarus, ID};
use omnivox_tts::contracts::PhysicalVoiceId;
use omnivox_tts::engine_parameters::{validate_query, CatalogueError};
use omnivox_tts::helper_protocol::parameters::*;
use omnivox_tts::native_parameters::*;
use omnivox_tts::voice_choices::VoiceStylePatch;
use omnivox_tts::{SynthesisRequest, TtsError};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

const SCHEMA: &str = "clarus.voice.v1";
static NEXT_RUNTIME: AtomicU64 = AtomicU64::new(1);

pub(super) struct ParameterState {
    identity: CatalogueIdentity,
    descriptors: Vec<ParameterDescriptor>,
    next_plan: AtomicU64,
    recent: Mutex<VecDeque<(String, ExplanationResult)>>,
}

#[derive(Clone)]
pub(super) struct Prepared {
    pub style: Settings,
    plan: Option<NativePlan>,
    degradation: Option<String>,
}

impl ParameterState {
    pub fn new(defaults: Settings) -> Self {
        let mut descriptors = Vec::new();
        let mut add =
            |id: &str, label: &str, help: &str, value_type, value: Option<NativeValue>| {
                descriptors.push(ParameterDescriptor {
                    id: id.into(),
                    label: label.into(),
                    help: help.into(),
                    group: "voice-quality".into(),
                    order: descriptors.len() as u32,
                    unit: None,
                    value_type,
                    scope: ParameterScope::Voice,
                    adjustable: true,
                    availability: ParameterAvailability {
                        status: AvailabilityStatus::Supported,
                        reason: None,
                    },
                    default: ParameterDefault {
                        source: if value.is_some() {
                            DefaultSource::QualifiedProfile
                        } else {
                            DefaultSource::Unknown
                        },
                        value,
                        reset_supported: true,
                    },
                    side_effects: vec![],
                });
            };
        add(
            "wideband",
            "Wideband audio",
            "Generate additional high frequencies at 22,050 Hz.",
            ValueType::Boolean {},
            Some(NativeValue::Boolean(defaults.wideband)),
        );
        add(
            "clarity",
            "Consonant clarity",
            "Auto selects crisp at rate 0.70 and full at 0.95.",
            ValueType::Enum {
                choices: [
                    (Clarity::Natural, "Natural"),
                    (Clarity::Crisp, "Crisp consonants"),
                    (Clarity::Full, "Full clarity"),
                    (Clarity::Auto, "Auto by rate"),
                ]
                .into_iter()
                .map(|(level, label)| EnumChoice {
                    value: level.name().into(),
                    label: label.into(),
                })
                .collect(),
            },
            Some(NativeValue::Enum(defaults.clarity.name().into())),
        );
        // The selected preset supplies these values. A missing numeric default
        // avoids unpacking any dictionaries just to browse a catalogue.
        for (id, label, help) in [
            (
                "head-size",
                "Head size",
                "Larger values give a deeper resonance at the same pitch.",
            ),
            (
                "roughness",
                "Roughness",
                "Increase the roughness of the voice.",
            ),
            (
                "breathiness",
                "Breathiness",
                "Increase the breath noise in the voice.",
            ),
        ] {
            add(
                id,
                label,
                help,
                ValueType::Integer {
                    minimum: 0,
                    maximum: 100,
                    step: 1,
                },
                None,
            );
        }
        Self {
            identity: CatalogueIdentity {
                schema_id: SCHEMA.into(),
                profile_id: "clarus.cca7e887.v1".into(),
                catalogue_revision: catalogue_revision(&descriptors, &[]),
                runtime_generation: NEXT_RUNTIME.fetch_add(1, Ordering::Relaxed),
            },
            descriptors,
            next_plan: AtomicU64::new(1),
            recent: Mutex::new(VecDeque::new()),
        }
    }

    fn catalogue(&self, voice_id: Option<String>) -> ParameterCatalogue {
        ParameterCatalogue {
            engine_id: ID.into(),
            identity: self.identity.clone(),
            voice_id,
            parameters: self.descriptors.clone(),
            mappings: vec![],
        }
    }

    pub fn query(
        &self,
        engine: &Clarus,
        query: CatalogueQuery,
    ) -> Result<CatalogueResult, CatalogueError> {
        validate_query(&query)?;
        if query.engine_id != ID {
            return Err(CatalogueError::Invalid(
                "Wrong engine for Clarus catalogue".into(),
            ));
        }
        if query.cursor.is_some()
            || query
                .expected_catalogue_revision
                .as_ref()
                .is_some_and(|r| r != &self.identity.catalogue_revision)
        {
            return Err(CatalogueError::Stale(
                "Clarus catalogue has changed or cursor is invalid".into(),
            ));
        }
        if query
            .voice_id
            .as_deref()
            .is_some_and(|v| engine.selection(v).is_err())
        {
            return Ok(CatalogueResult::Unavailable {
                reason: CatalogueUnavailable::VoiceUnavailable,
                message: "Clarus voice is unavailable".into(),
            });
        }
        Ok(CatalogueResult::Ready {
            identity: self.identity.clone(),
            voice_id: query.voice_id,
            parameters: self.descriptors.clone(),
            mappings: vec![],
            next_cursor: None,
        })
    }

    fn plan(
        &self,
        voice_id: &str,
        parameters: Option<&VoiceParameters>,
    ) -> Result<NativePlan, TtsError> {
        let catalogue = self.catalogue(Some(voice_id.into()));
        // These controls have no common ACSS mappings. Contextual pitch/rate
        // remains independent and cannot silently become a texture setting.
        compose(
            &catalogue,
            parameters
                .map(|p| &p.expected_identity)
                .unwrap_or(&self.identity),
            &PhysicalVoiceId::new(ID, voice_id),
            &BTreeMap::new(),
            parameters.map(|p| &p.native),
            &VoiceStylePatch::default(),
        )
        .map_err(|e| TtsError::InvalidParameter(e.to_string()))
    }

    pub fn prepare(
        &self,
        engine: &Clarus,
        request: &SynthesisRequest,
        parameters: &VoiceParameters,
    ) -> Result<Prepared, TtsError> {
        omnivox_tts::native_synthesis::validate_request(parameters)?;
        let voice = request.voice_id_for_engine(ID)?;
        engine.selection(voice)?;
        if parameters.native.engine_id != ID
            || parameters.native.schema_id != SCHEMA
            || parameters.expected_identity != self.identity
        {
            if parameters.unavailable_policy == UnavailablePolicy::CommonOnly {
                return Ok(Prepared {
                    style: engine.defaults,
                    plan: None,
                    degradation: Some(
                        "Clarus native settings belong to a different schema or runtime".into(),
                    ),
                });
            }
            return Err(TtsError::InvalidParameter(
                "Clarus native identity is stale or unsupported".into(),
            ));
        }
        let plan = self.plan(voice, Some(parameters))?;
        let mut style = engine.defaults;
        for (id, p) in &plan.parameters {
            match (id.as_str(), &p.value) {
                ("wideband", Some(NativeValue::Boolean(value))) => style.wideband = *value,
                ("clarity", Some(NativeValue::Enum(value))) => {
                    style.clarity = match value.as_str() {
                        "natural" => Clarity::Natural,
                        "crisp" => Clarity::Crisp,
                        "full" => Clarity::Full,
                        "auto" => Clarity::Auto,
                        _ => {
                            return Err(TtsError::InvalidParameter("Unknown Clarus clarity".into()))
                        }
                    };
                }
                ("head-size", Some(NativeValue::Integer(n))) => style.head_size = Some(*n as i32),
                ("roughness", Some(NativeValue::Integer(n))) => style.roughness = Some(*n as i32),
                ("breathiness", Some(NativeValue::Integer(n))) => {
                    style.breathiness = Some(*n as i32)
                }
                ("head-size" | "roughness" | "breathiness", None) => (),
                _ => {
                    return Err(TtsError::InvalidParameter(
                        "Invalid Clarus parameter".into(),
                    ))
                }
            }
        }
        Ok(Prepared {
            style,
            plan: Some(plan),
            degradation: None,
        })
    }

    fn explanation(
        plan: &NativePlan,
        evidence: Evidence,
        plan_id: Option<String>,
    ) -> ExplanationResult {
        ExplanationResult::Ready {
            evidence,
            plan_id,
            realized: RealizedVoice {
                engine_id: plan.realized.engine_id.clone(),
                voice_id: plan.realized.voice_id.clone(),
            },
            identity: plan.identity.clone(),
            parameters: plan
                .parameters
                .iter()
                .map(|(id, p)| ParameterEvidence {
                    id: id.clone(),
                    value: p.value.clone(),
                    origin: p.origin,
                    masked_native: p.masked_native,
                    read_back: false,
                })
                .collect(),
        }
    }

    pub fn applied(&self, prepared: &Prepared) -> NativeApplication {
        let Some(plan) = &prepared.plan else {
            return NativeApplication {
                status: ApplicationStatus::CommonOnly,
                plan_id: None,
                identity: None,
                masked_parameters: vec![],
                reason: prepared.degradation.clone(),
            };
        };
        let id = format!(
            "clarus-{}-{}",
            self.identity.runtime_generation,
            self.next_plan.fetch_add(1, Ordering::Relaxed)
        );
        let explanation = Self::explanation(plan, Evidence::AdapterApplied, Some(id.clone()));
        let mut recent = self.recent.lock().unwrap();
        if recent.len() == 32 {
            recent.pop_front();
        }
        recent.push_back((id.clone(), explanation));
        NativeApplication {
            status: ApplicationStatus::Applied,
            plan_id: Some(id),
            identity: Some(plan.identity.clone()),
            masked_parameters: vec![],
            reason: None,
        }
    }

    pub fn explain(
        &self,
        engine: &Clarus,
        source: ExplanationSource,
    ) -> Result<ExplanationResult, CatalogueError> {
        omnivox_tts::voice_explanation::validate_helper_source(&source)
            .map_err(CatalogueError::Invalid)?;
        match source {
            ExplanationSource::Applied { plan_id } => Ok(self
                .recent
                .lock()
                .unwrap()
                .iter()
                .find(|(id, _)| id == &plan_id)
                .map(|(_, e)| e.clone())
                .unwrap_or(ExplanationResult::Unavailable {
                    reason: ExplanationUnavailable::PlanExpired,
                    message: "Clarus plan is no longer retained".into(),
                })),
            ExplanationSource::Draft {
                settings,
                voice_parameters,
            } => {
                let voice = settings
                    .voice_id
                    .as_deref()
                    .or(engine.descriptor.default_voice_id.as_deref())
                    .ok_or_else(|| CatalogueError::Invalid("No Clarus voice".into()))?;
                if engine.selection(voice).is_err() {
                    return Ok(ExplanationResult::Unavailable {
                        reason: ExplanationUnavailable::VoiceUnavailable,
                        message: "Clarus voice is unavailable".into(),
                    });
                }
                let plan = self
                    .plan(voice, voice_parameters.as_deref())
                    .map_err(|e| CatalogueError::Invalid(e.to_string()))?;
                Ok(Self::explanation(&plan, Evidence::Planned, None))
            }
        }
    }
}
