//! Deterministic resolution of portable logical voices against runtime inventory.

use crate::contracts::{
    Availability, EngineDescriptor, EngineHealth, FallbackPolicy, LogicalVoiceDefinition,
    PhysicalVoiceId, TextRepertoire, VoiceDescriptor, VoiceSelector,
};
use crate::engine_configuration::EngineSelectionPermissions;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Maximum physical synthesis attempts for one admitted chunk.
pub const MAX_RUNTIME_SYNTHESIS_ATTEMPTS: usize = 4;

/// Update the batch-local inventory after an upstream synthesis failure.
/// Output failures, cancellation and committed PCM are handled by the caller.
pub fn exclude_failed_route(
    inventory: &mut [EngineDescriptor],
    realized: &PhysicalVoiceId,
    error: &crate::TtsError,
) -> bool {
    let Some(engine) = inventory
        .iter_mut()
        .find(|engine| engine.id == realized.engine_id)
    else {
        return false;
    };

    match error {
        crate::TtsError::VoiceNotFound(reason) => {
            if !engine.voices.iter().any(|voice| voice.id == *realized) {
                if let Some(voice) = engine.voice(&realized.voice_id) {
                    engine.voices.push(voice);
                }
            }
            let Some(voice) = engine.voices.iter_mut().find(|voice| voice.id == *realized) else {
                return false;
            };
            voice.availability = Availability::Unavailable {
                reason: reason.clone(),
            };
            true
        }
        crate::TtsError::NotAvailable => {
            engine.availability = Availability::Unavailable {
                reason: "runtime synthesis reported engine unavailable".to_owned(),
            };
            true
        }
        crate::TtsError::SynthesisFailed(reason) => {
            engine.health = EngineHealth::Failed {
                reason: reason.clone(),
            };
            true
        }
        crate::TtsError::InvalidParameter(_) => false,
    }
}

/// Stage at which a selector was considered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum ResolutionStage {
    Preference { index: usize },
    SameLanguageOnRequestedEngine,
    PreferredEngine { index: usize },
    GlobalDefault,
    FallbackEngine { index: usize },
}

/// Why a selector could not be used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ResolutionFailure {
    EngineNotFound {
        engine_id: String,
    },
    EngineUnavailable {
        engine_id: String,
        reason: String,
    },
    EngineFailed {
        engine_id: String,
        reason: String,
    },
    VoiceNotFound {
        id: PhysicalVoiceId,
    },
    VoiceUnavailable {
        id: PhysicalVoiceId,
        reason: String,
    },
    TextUnsupported {
        engine_id: String,
        text_repertoire: TextRepertoire,
        utf8_offset: usize,
        codepoint: u32,
    },
    NoMatchingVoice,
}

/// One failed selector, retained for diagnostics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolutionAttempt {
    pub stage: ResolutionStage,
    pub selector: VoiceSelector,
    pub failure: ResolutionFailure,
}

/// Why the realized voice was selected.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum ResolutionReason {
    Preferred,
    ExplicitAlternative { preference_index: usize },
    SameLanguageOnRequestedEngine,
    PreferredEngine { preferred_index: usize },
    GlobalDefault,
    LanguageTier { tier_index: usize },
    FallbackEngine { fallback_index: usize },
}

/// Successful late binding of one logical voice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceResolution {
    pub logical_voice_id: String,
    pub requested: Option<VoiceSelector>,
    pub realized: PhysicalVoiceId,
    pub reason: ResolutionReason,
    pub failed_attempts: Vec<ResolutionAttempt>,
}

/// No configured or policy fallback could speak the logical voice.
#[derive(Debug, Clone, PartialEq, Eq, Error, Serialize, Deserialize)]
#[error("no usable physical voice for logical voice {logical_voice_id}")]
pub struct VoiceResolutionError {
    pub logical_voice_id: String,
    pub attempts: Vec<ResolutionAttempt>,
}

/// Resolve a portable logical definition against current engine inventory.
///
/// Resolution is intentionally pure. Callers can rerun it after an engine or
/// voice failure using an updated inventory, without retaining stale bindings.
pub fn resolve_voice(
    engines: &[EngineDescriptor],
    definition: &LogicalVoiceDefinition,
    policy: &FallbackPolicy,
) -> Result<VoiceResolution, VoiceResolutionError> {
    resolve_voice_with_permissions(
        engines,
        definition,
        policy,
        None,
        &EngineSelectionPermissions::default(),
    )
}

/// Resolve a logical voice while excluding choices that cannot preserve TEXT.
pub fn resolve_voice_for_text(
    engines: &[EngineDescriptor],
    definition: &LogicalVoiceDefinition,
    policy: &FallbackPolicy,
    text: &str,
) -> Result<VoiceResolution, VoiceResolutionError> {
    resolve_voice_with_permissions(
        engines,
        definition,
        policy,
        Some(text),
        &EngineSelectionPermissions::default(),
    )
}

/// Resolve with immutable local registration permissions at every stage.
pub fn resolve_voice_with_permissions(
    engines: &[EngineDescriptor],
    definition: &LogicalVoiceDefinition,
    policy: &FallbackPolicy,
    text: Option<&str>,
    permissions: &EngineSelectionPermissions,
) -> Result<VoiceResolution, VoiceResolutionError> {
    let requested = definition.preferences.first().cloned();
    let mut attempts = Vec::new();

    for (index, selector) in definition.preferences.iter().enumerate() {
        let stage = ResolutionStage::Preference { index };
        match evaluate_selector(
            engines,
            selector,
            &policy.preferred_engines,
            text,
            permissions,
        ) {
            Ok(realized) => {
                let reason = if index == 0 {
                    ResolutionReason::Preferred
                } else {
                    ResolutionReason::ExplicitAlternative {
                        preference_index: index,
                    }
                };
                return Ok(success(definition, requested, realized, reason, attempts));
            }
            Err(failure) => attempts.push(ResolutionAttempt {
                stage,
                selector: selector.clone(),
                failure,
            }),
        }
    }

    if policy.allow_same_language_on_requested_engine {
        if let (Some(engine_id), Some(language)) = (
            requested.as_ref().and_then(VoiceSelector::engine_id),
            definition.language.as_ref(),
        ) {
            let selector = VoiceSelector::Properties {
                engine_id: Some(engine_id.to_owned()),
                language: Some(language.clone()),
                gender: None,
            };
            match evaluate_selector(
                engines,
                &selector,
                &policy.preferred_engines,
                text,
                permissions,
            ) {
                Ok(realized) => {
                    return Ok(success(
                        definition,
                        requested,
                        realized,
                        ResolutionReason::SameLanguageOnRequestedEngine,
                        attempts,
                    ));
                }
                Err(failure) => attempts.push(ResolutionAttempt {
                    stage: ResolutionStage::SameLanguageOnRequestedEngine,
                    selector,
                    failure,
                }),
            }
        }
    }

    for (index, engine_id) in policy.preferred_engines.iter().enumerate() {
        let selector = VoiceSelector::EngineDefault {
            engine_id: engine_id.clone(),
        };
        match evaluate_selector(
            engines,
            &selector,
            &policy.preferred_engines,
            text,
            permissions,
        ) {
            Ok(realized) => {
                return Ok(success(
                    definition,
                    requested,
                    realized,
                    ResolutionReason::PreferredEngine {
                        preferred_index: index,
                    },
                    attempts,
                ));
            }
            Err(failure) => attempts.push(ResolutionAttempt {
                stage: ResolutionStage::PreferredEngine { index },
                selector,
                failure,
            }),
        }
    }

    if let Some(selector) = &policy.global_default {
        match evaluate_selector(
            engines,
            selector,
            &policy.preferred_engines,
            text,
            permissions,
        ) {
            Ok(realized) => {
                return Ok(success(
                    definition,
                    requested,
                    realized,
                    ResolutionReason::GlobalDefault,
                    attempts,
                ));
            }
            Err(failure) => attempts.push(ResolutionAttempt {
                stage: ResolutionStage::GlobalDefault,
                selector: selector.clone(),
                failure,
            }),
        }
    }

    for (index, engine_id) in policy.fallback_engines.iter().enumerate() {
        let selector = VoiceSelector::EngineDefault {
            engine_id: engine_id.clone(),
        };
        match evaluate_selector(
            engines,
            &selector,
            &policy.preferred_engines,
            text,
            permissions,
        ) {
            Ok(realized) => {
                return Ok(success(
                    definition,
                    requested,
                    realized,
                    ResolutionReason::FallbackEngine {
                        fallback_index: index,
                    },
                    attempts,
                ));
            }
            Err(failure) => attempts.push(ResolutionAttempt {
                stage: ResolutionStage::FallbackEngine { index },
                selector,
                failure,
            }),
        }
    }

    Err(VoiceResolutionError {
        logical_voice_id: definition.id.clone(),
        attempts,
    })
}

fn success(
    definition: &LogicalVoiceDefinition,
    requested: Option<VoiceSelector>,
    realized: PhysicalVoiceId,
    reason: ResolutionReason,
    failed_attempts: Vec<ResolutionAttempt>,
) -> VoiceResolution {
    VoiceResolution {
        logical_voice_id: definition.id.clone(),
        requested,
        realized,
        reason,
        failed_attempts,
    }
}

fn evaluate_selector(
    engines: &[EngineDescriptor],
    selector: &VoiceSelector,
    preferred_engines: &[String],
    text: Option<&str>,
    permissions: &EngineSelectionPermissions,
) -> Result<PhysicalVoiceId, ResolutionFailure> {
    match selector {
        VoiceSelector::Exact(id) => evaluate_exact(engines, id, text, permissions),
        VoiceSelector::EngineDefault { engine_id } => {
            let engine = find_usable_engine(engines, engine_id, permissions)?;
            let voice = choose_voice(engine, None, None)?;
            ensure_text_supported(engine, voice, text)?;
            Ok(voice.id.clone())
        }
        VoiceSelector::Properties {
            engine_id,
            language,
            gender,
        } => {
            if let Some(engine_id) = engine_id {
                let engine = find_usable_engine(engines, engine_id, permissions)?;
                let voice = choose_voice(engine, language.as_deref(), *gender)?;
                ensure_text_supported(engine, voice, text)?;
                Ok(voice.id.clone())
            } else {
                choose_across_engines(
                    engines,
                    language.as_deref(),
                    *gender,
                    preferred_engines,
                    text,
                    permissions,
                )
            }
        }
    }
}

fn evaluate_exact(
    engines: &[EngineDescriptor],
    id: &PhysicalVoiceId,
    text: Option<&str>,
    permissions: &EngineSelectionPermissions,
) -> Result<PhysicalVoiceId, ResolutionFailure> {
    let engine = find_usable_engine(engines, &id.engine_id, permissions)?;
    let voice = engine
        .voice(&id.voice_id)
        .ok_or_else(|| ResolutionFailure::VoiceNotFound { id: id.clone() })?;

    match &voice.availability {
        Availability::Available => {
            ensure_text_supported(engine, &voice, text)?;
            Ok(voice.id)
        }
        Availability::Unavailable { reason } => Err(ResolutionFailure::VoiceUnavailable {
            id: id.clone(),
            reason: reason.clone(),
        }),
    }
}

fn find_usable_engine<'a>(
    engines: &'a [EngineDescriptor],
    engine_id: &str,
    permissions: &EngineSelectionPermissions,
) -> Result<&'a EngineDescriptor, ResolutionFailure> {
    if permissions.disabled(engine_id) {
        return Err(ResolutionFailure::EngineUnavailable {
            engine_id: engine_id.into(),
            reason: "disabled by local engine configuration".into(),
        });
    }
    let engine = engines
        .iter()
        .find(|engine| engine.id == engine_id)
        .ok_or_else(|| ResolutionFailure::EngineNotFound {
            engine_id: engine_id.to_owned(),
        })?;

    match &engine.availability {
        Availability::Unavailable { reason } => {
            return Err(ResolutionFailure::EngineUnavailable {
                engine_id: engine_id.to_owned(),
                reason: reason.clone(),
            });
        }
        Availability::Available => {}
    }

    if let EngineHealth::Failed { reason } = &engine.health {
        return Err(ResolutionFailure::EngineFailed {
            engine_id: engine_id.to_owned(),
            reason: reason.clone(),
        });
    }

    Ok(engine)
}

fn ensure_text_supported(
    engine: &EngineDescriptor,
    voice: &VoiceDescriptor,
    text: Option<&str>,
) -> Result<(), ResolutionFailure> {
    match text.and_then(|text| text_failure(engine, voice, text)) {
        Some(failure) => Err(failure),
        None => Ok(()),
    }
}

// Clarus accepts UTF-8 even when the active pack silently drops the letters.
// Check the chosen voice, without excluding the other packs on that engine.
fn unsupported_clarus_letter(voice: &VoiceDescriptor, text: &str) -> Option<(usize, char)> {
    if voice.id.engine_id != "clarus" || text.is_ascii() {
        return None;
    }
    let tag = voice.language.as_deref().unwrap_or_default();
    let language = tag.split_once('-').map_or(tag, |(language, _)| language);
    let japanese = language.eq_ignore_ascii_case("ja");
    let korean = language.eq_ignore_ascii_case("ko");
    let han = japanese || korean || language.eq_ignore_ascii_case("zh");
    // Match the Han, Hiragana, Katakana and Hangul scripts used by the
    // desktop routing rules. Common punctuation stays with its neighbours.
    text.char_indices().find(|&(_, ch)| match ch as u32 {
        // Hiragana and katakana, including half-width forms.
        0x3041..=0x3096
        | 0x309d..=0x309f
        | 0x30a1..=0x30fa
        | 0x30fd..=0x30ff
        | 0x31f0..=0x31ff
        | 0x32d0..=0x32fe
        | 0x3300..=0x3357
        | 0xff66..=0xff6f
        | 0xff71..=0xff9d
        | 0x1aff0..=0x1aff3
        | 0x1aff5..=0x1affb
        | 0x1affd..=0x1affe
        | 0x1b000..=0x1b122
        | 0x1b132
        | 0x1b150..=0x1b152
        | 0x1b155
        | 0x1b164..=0x1b167
        | 0x1f200 => !japanese,
        // Hangul syllables and jamo, including compatibility forms.
        0x1100..=0x11ff
        | 0x302e..=0x302f
        | 0x3131..=0x318e
        | 0x3200..=0x321e
        | 0x3260..=0x327e
        | 0xa960..=0xa97c
        | 0xac00..=0xd7a3
        | 0xd7b0..=0xd7c6
        | 0xd7cb..=0xd7fb
        | 0xffa0..=0xffbe
        | 0xffc2..=0xffc7
        | 0xffca..=0xffcf
        | 0xffd2..=0xffd7
        | 0xffda..=0xffdc => !korean,
        // Han is shared across the Chinese, Japanese and Korean packs.
        0x2e80..=0x2e99
        | 0x2e9b..=0x2ef3
        | 0x2f00..=0x2fd5
        | 0x3005
        | 0x3007
        | 0x3021..=0x3029
        | 0x3038..=0x303b
        | 0x3400..=0x4dbf
        | 0x4e00..=0x9fff
        | 0xf900..=0xfa6d
        | 0xfa70..=0xfad9
        | 0x16fe2..=0x16fe3
        | 0x16ff0..=0x16ff1
        | 0x20000..=0x2a6df
        | 0x2a700..=0x2b739
        | 0x2b740..=0x2b81d
        | 0x2b820..=0x2cea1
        | 0x2ceb0..=0x2ebe0
        | 0x2ebf0..=0x2ee5d
        | 0x2f800..=0x2fa1d
        | 0x30000..=0x3134a
        | 0x31350..=0x323af => !han,
        _ => false,
    })
}

fn text_failure(
    engine: &EngineDescriptor,
    voice: &VoiceDescriptor,
    text: &str,
) -> Option<ResolutionFailure> {
    engine
        .capabilities
        .text_repertoire
        .first_unsupported(text)
        .or_else(|| unsupported_clarus_letter(voice, text))
        .map(
            |(utf8_offset, character)| ResolutionFailure::TextUnsupported {
                engine_id: engine.id.clone(),
                text_repertoire: engine.capabilities.text_repertoire,
                utf8_offset,
                codepoint: u32::from(character),
            },
        )
}

fn choose_across_engines(
    engines: &[EngineDescriptor],
    language: Option<&str>,
    gender: Option<crate::contracts::VoiceGender>,
    preferred_engines: &[String],
    text: Option<&str>,
    permissions: &EngineSelectionPermissions,
) -> Result<PhysicalVoiceId, ResolutionFailure> {
    choose_across_matching(engines, preferred_engines, text, permissions, |voice| {
        language_matches(voice, language) && (gender.is_none() || voice.gender == gender)
    })
}

fn choose_across_matching(
    engines: &[EngineDescriptor],
    preferred_engines: &[String],
    text: Option<&str>,
    permissions: &EngineSelectionPermissions,
    matches: impl Fn(&VoiceDescriptor) -> bool,
) -> Result<PhysicalVoiceId, ResolutionFailure> {
    let mut candidates: Vec<&EngineDescriptor> = engines
        .iter()
        .filter(|engine| engine.can_synthesize() && permissions.permits_automatic(&engine.id))
        .collect();
    candidates.sort_by(|left, right| {
        let left_priority = preferred_engines
            .iter()
            .position(|engine_id| engine_id == &left.id)
            .unwrap_or(usize::MAX);
        let right_priority = preferred_engines
            .iter()
            .position(|engine_id| engine_id == &right.id)
            .unwrap_or(usize::MAX);
        left_priority
            .cmp(&right_priority)
            .then_with(|| left.id.cmp(&right.id))
    });

    let mut first_text_failure = None;
    for engine in candidates {
        let Ok(voice) = choose_matching(engine, &matches) else {
            continue;
        };
        if let Some(failure) = text.and_then(|text| text_failure(engine, voice, text)) {
            first_text_failure.get_or_insert(failure);
            continue;
        }
        return Ok(voice.id.clone());
    }

    Err(first_text_failure.unwrap_or(ResolutionFailure::NoMatchingVoice))
}

fn choose_voice<'a>(
    engine: &'a EngineDescriptor,
    language: Option<&str>,
    gender: Option<crate::contracts::VoiceGender>,
) -> Result<&'a VoiceDescriptor, ResolutionFailure> {
    choose_matching(engine, |voice| {
        language_matches(voice, language) && (gender.is_none() || voice.gender == gender)
    })
}

fn choose_matching(
    engine: &EngineDescriptor,
    matches: impl Fn(&VoiceDescriptor) -> bool,
) -> Result<&VoiceDescriptor, ResolutionFailure> {
    let mut voices: Vec<&VoiceDescriptor> = engine
        .voices
        .iter()
        .filter(|voice| voice.availability.is_available())
        .filter(|voice| matches(voice))
        .collect();

    voices.sort_by(|left, right| {
        let left_default = engine.default_voice_id.as_deref() == Some(&left.id.voice_id);
        let right_default = engine.default_voice_id.as_deref() == Some(&right.id.voice_id);
        right_default
            .cmp(&left_default)
            .then_with(|| left.id.voice_id.cmp(&right.id.voice_id))
    });

    voices
        .first()
        .copied()
        .ok_or(ResolutionFailure::NoMatchingVoice)
}

fn language_matches(voice: &VoiceDescriptor, requested: Option<&str>) -> bool {
    match (voice.language.as_deref(), requested) {
        (_, None) => true,
        (Some(actual), Some(requested)) => actual.eq_ignore_ascii_case(requested),
        (None, Some(_)) => false,
    }
}

pub mod language;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::{
        AcssCapabilities, AudioOutputMode, CancellationSupport, ConcurrencyModel,
        EngineCapabilities, MarkerCapabilities, NormalizedAcss, VoiceGender,
    };
    use crate::VoiceQuality;

    fn voice(engine_id: &str, voice_id: &str, language: &str) -> VoiceDescriptor {
        VoiceDescriptor {
            id: PhysicalVoiceId::new(engine_id, voice_id),
            display_name: voice_id.to_owned(),
            language: Some(language.to_owned()),
            gender: None,
            quality: VoiceQuality::Enhanced,
            availability: Availability::Available,
        }
    }

    fn engine(id: &str, default_voice_id: &str, voices: Vec<VoiceDescriptor>) -> EngineDescriptor {
        EngineDescriptor {
            id: id.to_owned(),
            display_name: id.to_owned(),
            version: None,
            availability: Availability::Available,
            health: EngineHealth::Healthy,
            capabilities: EngineCapabilities {
                acss: AcssCapabilities::default(),
                audio_output: AudioOutputMode::BufferedPcm,
                cancellation: CancellationSupport::PlaybackOnly,
                concurrency: ConcurrencyModel::Serialized,
                markers: MarkerCapabilities::default(),
                language_switching: false,
                text_repertoire: crate::contracts::TextRepertoire::Unicode,
                post_synthesis_dimensions: Vec::new(),
                native_extensions: Vec::new(),
            },
            voices,
            espeak_variants: Vec::new(),
            default_voice_id: Some(default_voice_id.to_owned()),
        }
    }

    fn logical(preferences: Vec<VoiceSelector>) -> LogicalVoiceDefinition {
        LogicalVoiceDefinition {
            id: "source-code".to_owned(),
            language: Some("en-US".to_owned()),
            preferences,
            acss: NormalizedAcss::default(),
            effects: Default::default(),
        }
    }

    fn exact(engine_id: &str, voice_id: &str) -> VoiceSelector {
        VoiceSelector::Exact(PhysicalVoiceId::new(engine_id, voice_id))
    }

    #[test]
    fn language_tiers_preserve_preference_order_permissions_and_palette_pins() {
        use language::{LanguageRequest, LanguageStage, MissingLanguage};
        let mut request: LanguageRequest = serde_json::from_value(serde_json::json!({
            "requested":"fr-CA","on_missing":"pause","tiers":[
            {"tag":"fr-CA","matching":"exact","voices":[{"engine_id":"b","voice_id":"z"}]},
            {"tag":"fr","matching":"range","voices":[]}]
        }))
        .unwrap();
        let mut engines = vec![
            engine(
                "a",
                "en",
                vec![voice("a", "en", "en"), voice("a", "fr", "fr-FR")],
            ),
            engine(
                "b",
                "a",
                vec![voice("b", "a", "FR-ca"), voice("b", "z", "fr-CA")],
            ),
        ];
        let policy = FallbackPolicy {
            preferred_engines: vec!["a".into()],
            ..Default::default()
        };
        let definition = logical(vec![exact("a", "en")]);
        let permissions = EngineSelectionPermissions::default();
        let resolve = |request: &LanguageRequest,
                       engines: &[EngineDescriptor],
                       permissions: &EngineSelectionPermissions,
                       reading| {
            request.resolve(
                engines,
                &definition,
                &policy,
                Some("bonjour"),
                permissions,
                reading,
            )
        };
        assert!(request.validate().is_ok());
        assert_eq!(
            resolve(&request, &engines, &permissions, false).unwrap().1,
            LanguageStage::Pinned
        );
        let (chosen, stage) = resolve(&request, &engines, &permissions, true).unwrap();
        assert_eq!(
            (chosen.realized, stage),
            (PhysicalVoiceId::new("b", "z"), LanguageStage::Tier(0))
        );
        let blocked = EngineSelectionPermissions::new(
            ["b".into()].into(),
            Default::default(),
            &Default::default(),
        );
        assert_eq!(
            resolve(&request, &engines, &blocked, true)
                .unwrap()
                .0
                .realized,
            PhysicalVoiceId::new("a", "fr")
        );
        exclude_failed_route(
            &mut engines,
            &PhysicalVoiceId::new("b", "z"),
            &crate::TtsError::VoiceNotFound("z".into()),
        );
        assert_eq!(
            resolve(&request, &engines, &permissions, true)
                .unwrap()
                .0
                .realized
                .voice_id,
            "a"
        );
        exclude_failed_route(
            &mut engines,
            &PhysicalVoiceId::new("b", "a"),
            &crate::TtsError::NotAvailable,
        );
        let (chosen, stage) = resolve(&request, &engines, &permissions, true).unwrap();
        assert_eq!(
            (chosen.realized.voice_id, stage),
            ("fr".into(), LanguageStage::Tier(1))
        );
        engines[0].voices[1].language = None;
        assert!(resolve(&request, &engines, &permissions, true).is_err());
        request.on_missing = MissingLanguage::Usual;
        assert_eq!(
            resolve(&request, &engines, &permissions, true).unwrap().1,
            LanguageStage::Usual
        );
    }

    #[test]
    fn external_engines_require_explicit_scope_or_local_automatic_permission() {
        use std::collections::BTreeSet;
        let external = engine(
            "aaa.external",
            "voice",
            vec![voice("aaa.external", "voice", "en-US")],
        );
        let shipped = engine("espeak", "en", vec![voice("espeak", "en", "en-US")]);
        let engines = [external.clone(), shipped];
        let external_ids = BTreeSet::from(["aaa.external".into()]);
        let restricted = EngineSelectionPermissions::new(
            BTreeSet::new(),
            external_ids.clone(),
            &BTreeSet::new(),
        );
        let automatic =
            EngineSelectionPermissions::new(BTreeSet::new(), external_ids.clone(), &external_ids);
        let properties = VoiceSelector::Properties {
            engine_id: None,
            language: Some("en-US".into()),
            gender: None,
        };
        let policy = FallbackPolicy {
            preferred_engines: vec!["aaa.external".into()],
            ..FallbackPolicy::default()
        };
        let definition = logical(vec![properties.clone()]);
        for text in [None, Some("ordinary text")] {
            let resolved =
                resolve_voice_with_permissions(&engines, &definition, &policy, text, &restricted)
                    .unwrap();
            assert_eq!(resolved.realized.engine_id, "espeak");
            let resolved =
                resolve_voice_with_permissions(&engines, &definition, &policy, text, &automatic)
                    .unwrap();
            assert_eq!(resolved.realized.engine_id, "aaa.external");
        }
        for selector in [
            exact("aaa.external", "voice"),
            VoiceSelector::EngineDefault {
                engine_id: "aaa.external".into(),
            },
            VoiceSelector::Properties {
                engine_id: Some("aaa.external".into()),
                language: Some("en-US".into()),
                gender: None,
            },
        ] {
            assert_eq!(
                resolve_voice_with_permissions(
                    &engines,
                    &logical(vec![selector]),
                    &FallbackPolicy::default(),
                    None,
                    &restricted
                )
                .unwrap()
                .realized
                .engine_id,
                "aaa.external"
            );
        }
        assert!(resolve_voice_with_permissions(
            std::slice::from_ref(&external),
            &definition,
            &FallbackPolicy::default(),
            None,
            &restricted
        )
        .is_err());
        let resolved = resolve_voice_with_permissions(
            std::slice::from_ref(&external),
            &definition,
            &policy,
            None,
            &restricted,
        )
        .unwrap();
        assert!(matches!(
            resolved.reason,
            ResolutionReason::PreferredEngine { .. }
        ));

        let mut registry =
            crate::logical_voices::LogicalVoiceRegistry::with_engine_permissions(restricted);
        let bindings = registry
            .register(1, vec![definition], policy, &engines)
            .unwrap();
        assert!(
            matches!(&bindings.bindings[0], crate::logical_voices::LogicalVoiceBinding::Resolved { resolution } if resolution.realized.engine_id == "espeak")
        );
    }

    #[test]
    fn local_disablement_applies_to_every_resolution_stage_even_with_automatic_permission() {
        use std::collections::BTreeSet;
        let id = "aaa.external";
        let ids = BTreeSet::from([id.into()]);
        let permissions = EngineSelectionPermissions::new(ids.clone(), ids.clone(), &ids);
        let engines = [engine(id, "voice", vec![voice(id, "voice", "en-US")])];
        let policy = FallbackPolicy {
            preferred_engines: vec![id.into()],
            fallback_engines: vec![id.into()],
            global_default: Some(exact(id, "voice")),
            allow_same_language_on_requested_engine: true,
        };
        let definition = logical(vec![
            exact(id, "voice"),
            VoiceSelector::EngineDefault {
                engine_id: id.into(),
            },
            VoiceSelector::Properties {
                engine_id: None,
                language: Some("en-US".into()),
                gender: None,
            },
        ]);
        let failed = resolve_voice_with_permissions(
            &engines,
            &definition,
            &policy,
            Some("speech"),
            &permissions,
        )
        .unwrap_err();
        assert_eq!(failed.attempts.len(), 7);
        assert!(failed
            .attempts
            .iter()
            .any(|a| matches!(a.stage, ResolutionStage::SameLanguageOnRequestedEngine)));
        assert!(failed
            .attempts
            .iter()
            .any(|a| matches!(a.stage, ResolutionStage::FallbackEngine { .. })));
    }

    #[test]
    fn exact_preferred_voice_wins() {
        let engines = vec![engine(
            "dectalk",
            "paul",
            vec![voice("dectalk", "paul", "en-US")],
        )];

        let resolution = resolve_voice(
            &engines,
            &logical(vec![exact("dectalk", "paul")]),
            &FallbackPolicy::default(),
        )
        .unwrap();

        assert_eq!(resolution.realized, PhysicalVoiceId::new("dectalk", "paul"));
        assert_eq!(resolution.reason, ResolutionReason::Preferred);
        assert!(resolution.failed_attempts.is_empty());
    }

    #[test]
    fn text_resolution_records_repertoire_degradation_before_fallback() {
        let mut helper = engine("eloquence", "v1", vec![voice("eloquence", "v1", "en-US")]);
        helper.capabilities.text_repertoire = TextRepertoire::Windows1252;
        let mut unicode = engine("espeak", "en-us", vec![voice("espeak", "en-us", "en-US")]);
        unicode.capabilities.text_repertoire = TextRepertoire::Unicode;
        let policy = FallbackPolicy {
            fallback_engines: vec!["espeak".to_owned()],
            ..FallbackPolicy::default()
        };

        let resolution = resolve_voice_for_text(
            &[helper, unicode],
            &logical(vec![exact("eloquence", "v1")]),
            &policy,
            "Élan 日本",
        )
        .unwrap();

        assert_eq!(resolution.realized, PhysicalVoiceId::new("espeak", "en-us"));
        assert!(matches!(
            resolution.failed_attempts[0].failure,
            ResolutionFailure::TextUnsupported {
                ref engine_id,
                text_repertoire: TextRepertoire::Windows1252,
                utf8_offset: 6,
                codepoint: 0x65e5,
            } if engine_id == "eloquence"
        ));
    }

    #[test]
    fn clarus_reports_the_first_skipped_letter_for_each_selector() {
        let engines = [engine(
            "clarus",
            "english",
            vec![voice("clarus", "english", "en-US")],
        )];
        for selector in [
            exact("clarus", "english"),
            VoiceSelector::EngineDefault {
                engine_id: "clarus".into(),
            },
            VoiceSelector::Properties {
                engine_id: Some("clarus".into()),
                language: Some("en-US".into()),
                gender: None,
            },
            VoiceSelector::Properties {
                engine_id: None,
                language: Some("en-US".into()),
                gender: None,
            },
        ] {
            let error = resolve_voice_for_text(
                &engines,
                &logical(vec![selector]),
                &FallbackPolicy::default(),
                "Élan「東京」",
            )
            .unwrap_err();
            assert_eq!(
                error.attempts[0].failure,
                ResolutionFailure::TextUnsupported {
                    engine_id: "clarus".into(),
                    text_repertoire: TextRepertoire::Unicode,
                    utf8_offset: "Élan「".len(),
                    codepoint: u32::from('東'),
                }
            );
        }
    }

    #[test]
    fn missing_preferred_voice_uses_explicit_alternative() {
        let engines = vec![engine(
            "eloquence",
            "reed",
            vec![voice("eloquence", "reed", "en-US")],
        )];
        let definition = logical(vec![exact("dectalk", "paul"), exact("eloquence", "reed")]);

        let resolution = resolve_voice(&engines, &definition, &FallbackPolicy::default()).unwrap();

        assert_eq!(
            resolution.realized,
            PhysicalVoiceId::new("eloquence", "reed")
        );
        assert_eq!(
            resolution.reason,
            ResolutionReason::ExplicitAlternative {
                preference_index: 1
            }
        );
        assert_eq!(resolution.failed_attempts.len(), 1);
    }

    #[test]
    fn same_language_fallback_prefers_engine_default() {
        let engines = vec![engine(
            "winrt",
            "zira",
            vec![
                voice("winrt", "david", "en-US"),
                voice("winrt", "zira", "en-US"),
            ],
        )];
        let policy = FallbackPolicy {
            allow_same_language_on_requested_engine: true,
            ..FallbackPolicy::default()
        };

        let resolution =
            resolve_voice(&engines, &logical(vec![exact("winrt", "missing")]), &policy).unwrap();

        assert_eq!(resolution.realized, PhysicalVoiceId::new("winrt", "zira"));
        assert_eq!(
            resolution.reason,
            ResolutionReason::SameLanguageOnRequestedEngine
        );
    }

    #[test]
    fn global_default_follows_logical_preferences() {
        let engines = vec![engine(
            "winrt",
            "david",
            vec![voice("winrt", "david", "en-US")],
        )];
        let policy = FallbackPolicy {
            global_default: Some(exact("winrt", "david")),
            ..FallbackPolicy::default()
        };

        let resolution =
            resolve_voice(&engines, &logical(vec![exact("dectalk", "paul")]), &policy).unwrap();

        assert_eq!(resolution.reason, ResolutionReason::GlobalDefault);
        assert_eq!(resolution.realized, PhysicalVoiceId::new("winrt", "david"));
    }

    #[test]
    fn configured_fallback_engines_are_tried_in_order() {
        let mut failed = engine("dectalk", "paul", vec![voice("dectalk", "paul", "en-US")]);
        failed.health = EngineHealth::Failed {
            reason: "helper exited".to_owned(),
        };
        let engines = vec![
            failed,
            engine("espeak", "en-us", vec![voice("espeak", "en-us", "en-US")]),
        ];
        let policy = FallbackPolicy {
            fallback_engines: vec!["dectalk".to_owned(), "espeak".to_owned()],
            ..FallbackPolicy::default()
        };

        let resolution = resolve_voice(&engines, &logical(Vec::new()), &policy).unwrap();

        assert_eq!(resolution.realized, PhysicalVoiceId::new("espeak", "en-us"));
        assert_eq!(
            resolution.reason,
            ResolutionReason::FallbackEngine { fallback_index: 1 }
        );
    }

    #[test]
    fn global_preferred_engines_follow_explicit_logical_alternatives() {
        let engines = vec![
            engine("winrt", "david", vec![voice("winrt", "david", "en-US")]),
            engine(
                "eloquence",
                "reed",
                vec![voice("eloquence", "reed", "en-US")],
            ),
        ];
        let policy = FallbackPolicy {
            preferred_engines: vec!["eloquence".to_owned(), "winrt".to_owned()],
            ..FallbackPolicy::default()
        };

        let global = resolve_voice(&engines, &logical(Vec::new()), &policy).unwrap();
        let explicit =
            resolve_voice(&engines, &logical(vec![exact("winrt", "david")]), &policy).unwrap();

        assert_eq!(global.realized, PhysicalVoiceId::new("eloquence", "reed"));
        assert_eq!(
            global.reason,
            ResolutionReason::PreferredEngine { preferred_index: 0 }
        );
        assert_eq!(explicit.realized, PhysicalVoiceId::new("winrt", "david"));
        assert_eq!(explicit.reason, ResolutionReason::Preferred);
    }

    #[test]
    fn property_selector_late_binds_to_each_environment() {
        let definition = logical(vec![VoiceSelector::Properties {
            engine_id: None,
            language: Some("en-US".to_owned()),
            gender: Some(VoiceGender::Male),
        }]);
        let mut david = voice("winrt", "david", "en-US");
        david.gender = Some(VoiceGender::Male);
        let mut reed = voice("eloquence", "reed", "en-US");
        reed.gender = Some(VoiceGender::Male);

        let work = resolve_voice(
            &[engine("winrt", "david", vec![david])],
            &definition,
            &FallbackPolicy::default(),
        )
        .unwrap();
        let home = resolve_voice(
            &[engine("eloquence", "reed", vec![reed])],
            &definition,
            &FallbackPolicy::default(),
        )
        .unwrap();

        assert_eq!(work.realized, PhysicalVoiceId::new("winrt", "david"));
        assert_eq!(home.realized, PhysicalVoiceId::new("eloquence", "reed"));
    }

    #[test]
    fn degraded_engine_remains_eligible() {
        let mut degraded = engine("dectalk", "paul", vec![voice("dectalk", "paul", "en-US")]);
        degraded.health = EngineHealth::Degraded {
            reason: "markers unavailable".to_owned(),
        };

        let resolution = resolve_voice(
            &[degraded],
            &logical(vec![exact("dectalk", "paul")]),
            &FallbackPolicy::default(),
        )
        .unwrap();

        assert_eq!(resolution.realized, PhysicalVoiceId::new("dectalk", "paul"));
    }

    #[test]
    fn resolution_can_be_repeated_after_runtime_failure() {
        let primary = engine("dectalk", "paul", vec![voice("dectalk", "paul", "en-US")]);
        let fallback = engine(
            "eloquence",
            "reed",
            vec![voice("eloquence", "reed", "en-US")],
        );
        let definition = logical(vec![exact("dectalk", "paul"), exact("eloquence", "reed")]);

        let first = resolve_voice(
            &[primary.clone(), fallback.clone()],
            &definition,
            &FallbackPolicy::default(),
        )
        .unwrap();
        let mut failed_primary = primary;
        failed_primary.health = EngineHealth::Failed {
            reason: "synthesis failed".to_owned(),
        };
        let retried = resolve_voice(
            &[failed_primary, fallback],
            &definition,
            &FallbackPolicy::default(),
        )
        .unwrap();

        assert_eq!(first.realized, PhysicalVoiceId::new("dectalk", "paul"));
        assert_eq!(retried.realized, PhysicalVoiceId::new("eloquence", "reed"));
    }

    #[test]
    fn total_failure_returns_all_diagnostic_attempts() {
        let policy = FallbackPolicy {
            global_default: Some(exact("winrt", "david")),
            fallback_engines: vec!["espeak".to_owned()],
            ..FallbackPolicy::default()
        };

        let error =
            resolve_voice(&[], &logical(vec![exact("dectalk", "paul")]), &policy).unwrap_err();

        assert_eq!(error.logical_voice_id, "source-code");
        assert_eq!(error.attempts.len(), 3);
        assert!(matches!(
            error.attempts[0].failure,
            ResolutionFailure::EngineNotFound { .. }
        ));
    }
    #[test]
    fn exact_espeak_variants_resolve_without_enumerating_combinations() {
        let mut engine = engine(
            "espeak",
            "espeak:en",
            vec![voice("espeak", "espeak:en", "en")],
        );
        engine.espeak_variants = vec![crate::contracts::EspeakVariantDescriptor {
            id: "m1".into(),
            display_name: "Male one".into(),
        }];
        let definition = logical(vec![exact("espeak", "espeak:en+m1")]);
        let policy = FallbackPolicy::default();
        let result = resolve_voice(&[engine.clone()], &definition, &policy).unwrap();
        assert_eq!(result.realized.voice_id, "espeak:en+m1");
        assert_eq!(engine.voices.len(), 1);
        for id in [
            "espeak:missing+m1",
            "espeak:en+missing",
            "espeak:en+../m1",
            "espeak:en+m1+f1",
            "en+m1",
        ] {
            assert!(engine.voice(id).is_none(), "{id}");
        }
        engine.availability = Availability::Unavailable {
            reason: "disabled".into(),
        };
        assert!(resolve_voice(&[engine.clone()], &definition, &policy).is_err());
        engine.availability = Availability::Available;
        engine.espeak_variants.clear(); // An older descriptor cannot promise variant support.
        assert!(resolve_voice(&[engine], &definition, &policy).is_err());
    }
}
