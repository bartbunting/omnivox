//! Connect a desktop voice attempt to the shared dispatch processor.

use super::{EffectOwner, PreparedVoiceAttempt};

pub(super) fn owner_for_attempt(attempt: &PreparedVoiceAttempt) -> EffectOwner {
    if attempt.kind == crate::routing::choice::VoiceAttemptKind::Legacy {
        return EffectOwner::Legacy;
    }
    EffectOwner::Layered {
        registry_generation: attempt.registry_generation,
        logical_voice_id: attempt.resolution.logical_voice_id.clone(),
        choice_id: attempt.choice_id.clone(),
        realized: attempt.resolution.realized.clone(),
    }
}
