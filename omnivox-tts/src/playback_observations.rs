//! Audio accepted for a private preview and voices that reached playback.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::contracts::{AcssDimension, PhysicalVoiceId, PostSynthesisDimension};
use crate::voice_choices::AudioChoiceIdentity;
use crate::voice_preview_v2::MAX_ACCEPTED_AUDIO_CHOICES;
use crate::voice_preview_v3::NativeAudioChoiceIdentity;

#[derive(Default)]
pub struct PreviewAudioEvidence {
    pub realizations: Vec<PhysicalVoiceId>,
    pub truncated: bool,
    pub degraded_acss: Vec<AcssDimension>,
    pub degraded_effects: Vec<PostSynthesisDimension>,
}

impl PreviewAudioEvidence {
    pub fn record(
        &mut self,
        voice: &PhysicalVoiceId,
        acss: &[AcssDimension],
        effects: &[PostSynthesisDimension],
    ) {
        if !self.realizations.contains(voice) {
            if self.realizations.len() < 32 {
                self.realizations.push(voice.clone());
            } else {
                self.truncated = true;
            }
        }
        for dimension in acss {
            if !self.degraded_acss.contains(dimension) {
                self.degraded_acss.push(*dimension);
            }
        }
        for dimension in effects {
            if !self.degraded_effects.contains(dimension) {
                self.degraded_effects.push(*dimension);
            }
        }
    }
}

#[derive(Clone)]
pub struct VoiceObservation {
    identity: Arc<NativeAudioChoiceIdentity>,
    started: Arc<AtomicBool>,
    source_started: Arc<AtomicBool>,
    last_started: Arc<Mutex<Option<Arc<NativeAudioChoiceIdentity>>>>,
}

impl VoiceObservation {
    /// Called only by the source's first nonempty frame cue. Work is bounded:
    /// no formatting, allocation, registry lookup, producer lock or output I/O.
    pub fn first_frame(&self) {
        if self.source_started.swap(true, Ordering::AcqRel) {
            return;
        }
        self.started.store(true, Ordering::Release);
        *self.last_started.lock().unwrap() = Some(Arc::clone(&self.identity));
    }
}

#[derive(Default)]
pub struct VoiceObservations {
    accepted: Vec<VoiceObservation>,
    truncated: bool,
    last_started: Arc<Mutex<Option<Arc<NativeAudioChoiceIdentity>>>>,
}

pub struct VoiceObservationSnapshot {
    pub accepted: Vec<(AudioChoiceIdentity, bool)>,
    pub truncated: bool,
    pub last_started: Option<AudioChoiceIdentity>,
}

pub struct NativeVoiceObservationSnapshot {
    pub accepted: Vec<(NativeAudioChoiceIdentity, bool)>,
    pub truncated: bool,
    pub last_started: Option<NativeAudioChoiceIdentity>,
}

impl VoiceObservations {
    /// Allocate on the producer before enqueue. Playback may win the acceptance race.
    pub fn prepare(&self, identity: NativeAudioChoiceIdentity) -> Result<VoiceObservation, String> {
        identity.validate()?;
        let existing = self.accepted.iter().find(|item| *item.identity == identity);
        Ok(VoiceObservation {
            identity: existing.map_or_else(|| Arc::new(identity), |item| item.identity.clone()),
            started: existing.map_or_else(
                || Arc::new(AtomicBool::new(false)),
                |item| item.started.clone(),
            ),
            source_started: Arc::new(AtomicBool::new(false)),
            last_started: self.last_started.clone(),
        })
    }

    /// Success of a nonempty enqueue, or published progressive frames even on error.
    pub fn accept(&mut self, observation: &VoiceObservation) {
        if self
            .accepted
            .iter()
            .any(|item| item.identity == observation.identity)
        {
            return;
        }
        if self.accepted.len() == MAX_ACCEPTED_AUDIO_CHOICES {
            self.truncated = true;
        } else {
            self.accepted.push(observation.clone());
        }
    }

    /// Terminal callers must wait for ALL source tickets before taking this snapshot.
    pub fn snapshot(&self) -> VoiceObservationSnapshot {
        let native = self.native_snapshot();
        VoiceObservationSnapshot {
            accepted: native
                .accepted
                .into_iter()
                .map(|(id, started)| (id.common(), started))
                .collect(),
            truncated: native.truncated,
            last_started: native.last_started.map(|id| id.common()),
        }
    }
    pub fn native_snapshot(&self) -> NativeVoiceObservationSnapshot {
        let last_started = self.last_started.lock().unwrap().clone();
        NativeVoiceObservationSnapshot {
            accepted: self
                .accepted
                .iter()
                .map(|item| {
                    (
                        (*item.identity).clone(),
                        item.started.load(Ordering::Acquire),
                    )
                })
                .collect(),
            truncated: self.truncated,
            last_started: last_started.map(|identity| (*identity).clone()),
        }
    }
}
