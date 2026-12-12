//! Ordered language tiers frozen with a single presentation.
use super::*;
use crate::logical_voices::{
    valid_engine_id, valid_physical_voice_id, MAX_LANGUAGE_TAG_BYTES, MAX_VOICE_PREFERENCES,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanguageMatch {
    Exact,
    Range,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LanguageTier {
    pub tag: String,
    pub matching: LanguageMatch,
    #[serde(deserialize_with = "language_voices")]
    pub voices: Vec<PhysicalVoiceId>,
}

fn language_voices<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Vec<PhysicalVoiceId>, D::Error> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Voice {
        engine_id: String,
        voice_id: String,
    }
    Ok(Vec::<Voice>::deserialize(d)?
        .into_iter()
        .map(|v| PhysicalVoiceId::new(v.engine_id, v.voice_id))
        .collect())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissingLanguage {
    Usual,
    Pause,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LanguageRequest {
    pub requested: String,
    pub tiers: Vec<LanguageTier>,
    pub on_missing: MissingLanguage,
}

fn valid_tag(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let first = parts.next().unwrap_or_default();
    (1..=8).contains(&first.len())
        && first.bytes().all(|b| b.is_ascii_alphabetic())
        && !first.eq_ignore_ascii_case("und")
        && tag.len() <= MAX_LANGUAGE_TAG_BYTES
        && parts.all(|p| (1..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()))
}

impl LanguageTier {
    fn accepts(&self, voice: &VoiceDescriptor) -> bool {
        voice.language.as_deref().is_some_and(|tag| {
            valid_tag(tag)
                && (self.tag.eq_ignore_ascii_case(tag)
                    || (self.matching == LanguageMatch::Range
                        && tag.as_bytes().get(self.tag.len()) == Some(&b'-')
                        && self.tag.eq_ignore_ascii_case(&tag[..self.tag.len()])))
        })
    }
}

impl LanguageRequest {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !valid_tag(&self.requested) || self.tiers.is_empty() || self.tiers.len() > 16 {
            return Err("expected a language tag and one to 16 language tiers");
        }
        if !self.tiers.iter().all(|tier| {
            valid_tag(&tier.tag)
                && tier
                    .voices
                    .iter()
                    .all(|v| valid_engine_id(&v.engine_id) && valid_physical_voice_id(&v.voice_id))
        }) || self
            .tiers
            .iter()
            .map(|tier| tier.voices.len())
            .sum::<usize>()
            > MAX_VOICE_PREFERENCES
        {
            return Err("invalid language tier or too many preferred voices");
        }
        Ok(())
    }

    pub fn payload_bytes(&self) -> usize {
        self.requested.len()
            + self
                .tiers
                .iter()
                .map(|tier| {
                    std::mem::size_of::<LanguageTier>()
                        + tier.tag.len()
                        + tier
                            .voices
                            .iter()
                            .map(|v| {
                                std::mem::size_of::<PhysicalVoiceId>()
                                    + v.engine_id.len()
                                    + v.voice_id.len()
                            })
                            .sum::<usize>()
                })
                .sum::<usize>()
    }

    /// An explicit palette pin on a named role keeps its authority. The reading
    /// voice and anonymous text take the requested language before their usual voice.
    pub fn resolve(
        &self,
        engines: &[EngineDescriptor],
        definition: &LogicalVoiceDefinition,
        policy: &FallbackPolicy,
        text: Option<&str>,
        permissions: &EngineSelectionPermissions,
        reading_voice: bool,
    ) -> Result<(VoiceResolution, LanguageStage), VoiceResolutionError> {
        let usual = resolve_voice_with_permissions(engines, definition, policy, text, permissions);
        if let Some(resolution) = usual.as_ref().ok().filter(|_| !reading_voice) {
            let index = match resolution.reason {
                ResolutionReason::Preferred => Some(0),
                ResolutionReason::ExplicitAlternative { preference_index } => {
                    Some(preference_index)
                }
                _ => None,
            };
            if index.is_some_and(|i| {
                matches!(definition.preferences.get(i), Some(VoiceSelector::Exact(_)))
            }) {
                return usual.map(|r| (r, LanguageStage::Pinned));
            }
        }
        for (tier_index, tier) in self.tiers.iter().enumerate() {
            let preferred = tier.voices.iter().find_map(|id| {
                let voice = engines
                    .iter()
                    .find(|e| e.id == id.engine_id)?
                    .voice(&id.voice_id)?;
                if tier.accepts(&voice) {
                    evaluate_exact(engines, id, text, permissions).ok()
                } else {
                    None
                }
            });
            let palette_choice = || {
                let resolution = usual.as_ref().ok()?;
                if !matches!(
                    resolution.reason,
                    ResolutionReason::Preferred | ResolutionReason::ExplicitAlternative { .. }
                ) {
                    return None;
                }
                let id = &resolution.realized;
                let voice = engines
                    .iter()
                    .find(|e| e.id == id.engine_id)?
                    .voice(&id.voice_id)?;
                tier.accepts(&voice).then(|| id.clone())
            };
            let chosen = preferred.or_else(palette_choice).or_else(|| {
                choose_across_matching(
                    engines,
                    &policy.preferred_engines,
                    text,
                    permissions,
                    |voice| tier.accepts(voice),
                )
                .ok()
            });
            if let Some(id) = chosen {
                let stage = LanguageStage::Tier(tier_index);
                // Preserve a palette row's tuning only if the row actually selected this voice.
                if usual.as_ref().is_ok_and(|r| r.realized == id) {
                    return usual.map(|r| (r, stage));
                }
                let reason = ResolutionReason::LanguageTier { tier_index };
                let resolution = success(
                    definition,
                    definition.preferences.first().cloned(),
                    id,
                    reason,
                    Vec::new(),
                );
                return Ok((resolution, stage));
            }
        }
        if self.on_missing == MissingLanguage::Usual {
            usual.map(|r| (r, LanguageStage::Usual))
        } else {
            Err(VoiceResolutionError {
                logical_voice_id: definition.id.clone(),
                attempts: Vec::new(),
            })
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LanguageStage {
    Tier(usize),
    Pinned,
    Usual,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_range_ends_on_a_subtag_boundary_and_requires_known_metadata() {
        let tier = LanguageTier {
            tag: "zh-Hant".into(),
            matching: LanguageMatch::Range,
            voices: vec![],
        };
        let mut voice = VoiceDescriptor {
            id: PhysicalVoiceId::new("a", "one"),
            display_name: "One".into(),
            language: None,
            gender: None,
            quality: crate::VoiceQuality::Enhanced,
            availability: Availability::Available,
        };
        for (tag, expected) in [
            ("zh-hant-TW", true),
            ("ZH-HANT", true),
            ("zh-Hans", false),
            ("zh-Hantfoo", false),
            ("zh", false),
            ("und", false),
            ("zh-Hant-", false),
        ] {
            voice.language = Some(tag.to_owned());
            assert_eq!(tier.accepts(&voice), expected, "{tag}");
        }
        voice.language = None;
        assert!(!tier.accepts(&voice));
    }
}
