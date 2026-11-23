//! Render the phone's boundary cues on the same sample clock as desktop
//! presentations. Apple supplies native speech PCM in arbitrary chunks.
use omnivox_audio::{
    AudioBuffer, CancellationToken, PreparedAudioResource, ProgressivePcmCanonicalizer,
    RenderedTimelineWindow, TimelineAudioRenderer, ToneGenerator, MAX_TIMELINE_ACTIONS_PER_WINDOW,
};
use omnivox_core::timeline::{
    ActionAffinity, AudioActionMode, EffectBus, PresentationPosition, ResolvedTimelineAction,
    ScheduledTimeline, TimelineAction, TimelineActionId, TimelineActionKind,
};

/// A rich standalone tone freezes its own gain and the dispatch lane's output settings.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ToneRecipe {
    pub tone: omnivox_core::tone::ToneParameters,
    pub gain: f32,
    pub channels: omnivox_core::ChannelMode,
}

impl ToneRecipe {
    pub fn render(&self, token: &CancellationToken) -> Option<AudioBuffer> {
        if !(0.0..=1.0).contains(&self.gain) {
            return None;
        }
        let state = omnivox_core::TtsState {
            tone_volume: self.gain,
            tone_routing: omnivox_core::state::AudioRouting::new(0, self.channels),
            ..Default::default()
        };
        omnivox_tts::timeline_playback::prepare_shaped_tone_audio(&self.tone, &state, &|| {
            token.is_cancelled()
        })
        .ok()
    }
}

#[derive(Default)]
pub(crate) struct MixClock {
    renderer: TimelineAudioRenderer,
    pending: Vec<PreparedAudioResource>,
    actions: Vec<ResolvedTimelineAction>,
    pending_frames: usize,
    voice: Option<(u32, u16, ProgressivePcmCanonicalizer)>,
}

/// The synthesizer supplies native frame offsets for a single continuous span.
#[repr(C)]
pub(crate) struct ToneMark {
    pub frame: u32,
    pub hz: f32,
    pub ms: u32,
    pub gain: f32,
    pub insert: bool,
}

pub(crate) fn canonical_voice(
    samples: &[f32],
    rate: u32,
    channels: u16,
    token: &CancellationToken,
) -> Option<AudioBuffer> {
    if !(1..=2).contains(&channels)
        || !(8000..=192000).contains(&rate)
        || !samples.len().is_multiple_of(channels as usize)
        || samples.len() / channels as usize > 120 * rate as usize
        || token.is_cancelled()
    {
        return None;
    }
    let mut converter = ProgressivePcmCanonicalizer::new(rate, channels).ok()?;
    let mut dry = AudioBuffer::empty();
    for part in samples.chunks(8192 * channels as usize) {
        if token.is_cancelled() {
            return None;
        }
        for window in converter.push_interleaved_f32(part).ok()? {
            dry.samples.extend(window.samples);
        }
    }
    for window in converter.finish().ok()? {
        dry.samples.extend(window.samples);
    }
    Some(dry)
}

impl MixClock {
    pub(crate) fn marked(
        &mut self,
        samples: &[f32],
        rate: u32,
        channels: u16,
        marks: &[ToneMark],
        token: &CancellationToken,
    ) -> Option<AudioBuffer> {
        if token.is_cancelled()
            || self.voice.is_some()
            || !(1..=2).contains(&channels)
            || !(8000..=192000).contains(&rate)
            || !samples.len().is_multiple_of(channels as usize)
            || samples.len() / channels as usize > 120 * rate as usize
        {
            return None;
        }
        let source_frames = samples.len() / channels as usize;
        let dry = canonical_voice(samples, rate, channels, token)?;
        for mark in marks {
            if mark.frame as usize > source_frames {
                return None;
            }
            self.tone(mark.insert, mark.hz, mark.ms, mark.gain, token)?;
            // Scale native frames once, with the desktop synthesis rounding rule.
            let frame = (u64::from(mark.frame) * 44100 + u64::from(rate / 2)) / u64::from(rate);
            self.actions.last_mut()?.source_frame = frame.min(dry.frame_count() as u64);
        }
        if token.is_cancelled() {
            return None;
        }
        self.window(&dry, false).map(|window| window.audio)
    }

    pub(crate) fn tone(
        &mut self,
        insert: bool,
        hz: f32,
        ms: u32,
        gain: f32,
        token: &CancellationToken,
    ) -> Option<()> {
        if !(hz > 0.0 && hz <= 24000.0 && (0.0..=1.0).contains(&gain)) {
            return None;
        }
        self.queue_tone(insert, ms, token, || {
            ToneGenerator::generate_interruptible(hz, ms, gain, &|| token.is_cancelled()).ok()
        })
    }

    pub(crate) fn shaped_tone(
        &mut self,
        insert: bool,
        recipe: &ToneRecipe,
        token: &CancellationToken,
    ) -> Option<()> {
        self.queue_tone(insert, recipe.tone.duration_ms, token, || {
            recipe.render(token)
        })
    }

    fn queue_tone(
        &mut self,
        insert: bool,
        ms: u32,
        token: &CancellationToken,
        render: impl FnOnce() -> Option<AudioBuffer>,
    ) -> Option<()> {
        let frames = (u64::from(ms) * 44100).div_ceil(1000);
        if !(1..=60000).contains(&ms)
            || self.actions.len() >= MAX_TIMELINE_ACTIONS_PER_WINDOW
            || self.pending_frames as u64 + frames > 64 * 1024 * 1024 / 8
            || token.is_cancelled()
        {
            return None;
        }
        let pcm = render()?;
        let id = TimelineActionId::new(self.actions.len().to_string()).ok()?;
        self.actions.push(ResolvedTimelineAction {
            source_frame: 0,
            action: TimelineAction {
                id: id.clone(),
                position: PresentationPosition::SpanBoundary {
                    span_id: 0,
                    affinity: ActionAffinity::Before,
                },
                kind: TimelineActionKind::Audio {
                    mode: if insert {
                        AudioActionMode::Insert
                    } else {
                        AudioActionMode::Overlay
                    },
                    duration_frames: pcm.frame_count() as u64,
                    volume: 1.0,
                    effect_bus: EffectBus::Dry,
                },
            },
        });
        self.pending_frames += pcm.frame_count();
        self.pending.push(PreparedAudioResource::new(id, pcm));
        Some(())
    }

    fn window(&mut self, primary: &AudioBuffer, last: bool) -> Option<RenderedTimelineWindow> {
        let timeline = ScheduledTimeline::build(
            primary.frame_count() as u64,
            std::mem::take(&mut self.actions),
        )
        .ok()?;
        let result = self
            .renderer
            .render_window(primary, &timeline, &self.pending, last)
            .ok();
        self.pending.clear();
        self.pending_frames = 0;
        result
    }

    pub(crate) fn speech(
        &mut self,
        samples: &[f32],
        rate: u32,
        channels: u16,
        end: bool,
        token: &CancellationToken,
    ) -> Option<AudioBuffer> {
        if token.is_cancelled() {
            return None;
        }
        let mut buffers = if samples.is_empty() {
            Vec::new()
        } else {
            if self.voice.is_none() {
                self.voice = Some((
                    rate,
                    channels,
                    ProgressivePcmCanonicalizer::new(rate, channels).ok()?,
                ));
            }
            let (old_rate, old_channels, converter) = self.voice.as_mut()?;
            if (*old_rate, *old_channels) != (rate, channels) {
                return None;
            }
            converter.push_interleaved_f32(samples).ok()?
        };
        if end {
            if let Some((_, _, mut converter)) = self.voice.take() {
                buffers.extend(converter.finish().ok()?);
            }
        }
        let mut primary = AudioBuffer::empty();
        for buffer in buffers {
            primary.samples.extend(buffer.samples);
        }
        if token.is_cancelled() {
            return None;
        }
        if primary.is_empty() || (self.pending.is_empty() && !self.renderer.has_overlay_carry()) {
            return Some(primary);
        }
        self.window(&primary, false).map(|window| window.audio)
    }

    pub(crate) fn finish(&mut self, play_pending: bool) -> Option<RenderedTimelineWindow> {
        if !play_pending {
            // The direct voice fallback will deliver the unplayed prefix.
            self.pending.clear();
            self.actions.clear();
            self.pending_frames = 0;
        }
        self.window(&AudioBuffer::empty(), true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_and_eight_columns_overlay_speech_at_the_first_frame() {
        let token = CancellationToken::new();
        for ms in [130, 210] {
            let mut phone = MixClock::default();
            phone.tone(false, 250.0, ms, 0.5, &token).unwrap();
            let desktop = ToneGenerator::generate(250.0, ms, 0.5);
            let mut heard = Vec::new();
            for (count, end) in [(900, false), (2048, false), (10000, true)] {
                let window = phone
                    .speech(&vec![0.25; count], 44100, 1, end, &token)
                    .unwrap();
                assert_eq!(window.frame_count(), count);
                heard.extend(window.samples);
            }
            for (i, sample) in heard.iter().enumerate() {
                assert_eq!(
                    *sample,
                    0.25 + desktop.samples.get(i).copied().unwrap_or(0.0)
                );
            }
            assert!(phone.finish(true).unwrap().overlay_tail.is_none());
        }
    }

    #[test]
    fn capital_insert_is_exactly_the_desktop_tone_between_voice_samples() {
        let token = CancellationToken::new();
        let mut phone = MixClock::default();
        let first = phone.speech(&[0.25; 42], 44100, 2, true, &token).unwrap();
        assert_eq!(first.samples, [0.25; 42]);
        phone.tone(true, 440.0, 20, 1.0, &token).unwrap();
        let second = phone.speech(&[0.15; 24], 44100, 2, true, &token).unwrap();
        let desktop = ToneGenerator::generate(440.0, 20, 1.0);
        assert_eq!(desktop.frame_count(), 882);
        assert_eq!(second.frame_count(), 882 + 12);
        assert_eq!(&second.samples[..1764], &desktop.samples);
        assert_eq!(&second.samples[1764..], &[0.15; 24]);
    }

    #[test]
    fn inner_bookmark_in_one_22050_hz_utterance_preserves_every_other_sample() {
        let token = CancellationToken::new();
        let mut phone = MixClock::default();
        let input = (0..4400)
            .map(|n| (n as f32 * 0.03).sin() * 0.2)
            .collect::<Vec<_>>();
        let dry = MixClock::default()
            .marked(&input, 22050, 1, &[], &token)
            .unwrap();
        let mark = ToneMark {
            frame: 1600,
            hz: 440.0,
            ms: 20,
            gain: 0.5,
            insert: true,
        };
        let wet = phone.marked(&input, 22050, 1, &[mark], &token).unwrap();
        let tone = ToneGenerator::generate(440.0, 20, 0.5);
        let boundary = 3200 * 2;
        assert_eq!(wet.frame_count(), dry.frame_count() + 882);
        assert_eq!(&wet.samples[..boundary], &dry.samples[..boundary]);
        assert_eq!(&wet.samples[boundary..boundary + 1764], &tone.samples);
        assert_eq!(&wet.samples[boundary + 1764..], &dry.samples[boundary..]);
    }

    #[test]
    fn final_overlay_tail_and_unheard_fallback_cues_have_separate_lifetimes() {
        let token = CancellationToken::new();
        let mut phone = MixClock::default();
        phone.tone(false, 250.0, 130, 0.5, &token).unwrap();
        let voice = phone.speech(&[0.0; 100], 44100, 1, true, &token).unwrap();
        phone.tone(true, 440.0, 20, 1.0, &token).unwrap();
        let remaining = phone.finish(false).unwrap();
        assert!(remaining.audio.is_empty());
        let mut samples = voice.samples;
        samples.extend(remaining.overlay_tail.unwrap().samples);
        assert_eq!(samples, ToneGenerator::generate(250.0, 130, 0.5).samples);
        token.cancel();
        assert!(phone.speech(&[0.1], 44100, 1, false, &token).is_none());
    }
}
