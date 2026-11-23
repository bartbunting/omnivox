//! Optional gain for a phone's synthesized voice before desktop effects and cues.
use omnivox_audio::{buffer::SAMPLE_RATE, AudioBuffer};

#[derive(Default)]
pub(crate) struct SpeechLoudness(Option<PeakLimiter>);

struct PeakLimiter {
    boost: f32,
    gain: f32,
    release: f32,
}

impl SpeechLoudness {
    pub(crate) fn set(&mut self, db: u8) {
        self.0 = (db > 0).then(|| PeakLimiter {
            boost: 10.0f32.powf(f32::from(db.min(6)) / 20.0),
            gain: 1.0,
            release: 1.0 - (-1.0 / (0.05 * SAMPLE_RATE as f32)).exp(),
        });
    }

    pub(crate) fn apply(&mut self, pcm: &mut AudioBuffer) {
        let Some(limiter) = &mut self.0 else { return };
        // Limit both channels together, before adding cues. Immediate attack
        // preserves event times. A 50 ms release avoids boosting each trough.
        const CEILING: f32 = 0.8912509; // -1 dBFS
        for frame in pcm.samples.chunks_exact_mut(2) {
            let peak = frame[0].abs().max(frame[1].abs()) * limiter.boost;
            let allowed = if peak > CEILING { CEILING / peak } else { 1.0 };
            limiter.gain = allowed.min(limiter.gain + (1.0 - limiter.gain) * limiter.release);
            let scale = limiter.gain * limiter.boost;
            frame[0] *= scale;
            frame[1] *= scale;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bypass_is_exact_and_boost_keeps_stereo_balance_and_frame_count() {
        let quiet: Vec<f32> = (0..6000).flat_map(|_| [0.10, -0.05]).collect();
        let input = [&quiet[..8], &[1.0, -0.5], &quiet].concat();
        let mut full = AudioBuffer::new(input.clone());
        let mut limiter = SpeechLoudness::default();
        limiter.apply(&mut full);
        assert_eq!(full.samples, input);
        limiter.set(6);
        limiter.apply(&mut full);
        assert_eq!(full.samples.len(), input.len());
        assert!((full.samples[0] - 0.1995262).abs() < 0.000001);
        assert!((full.samples[8] - 0.8912509).abs() < 0.000001);
        assert!(full.samples[10] < full.samples[100] && full.samples[100] < full.samples[6000]);
        assert!(full.samples.chunks_exact(2).all(|p| p[1] == -p[0] * 0.5));
        let mut split = SpeechLoudness::default();
        split.set(6);
        let mut windows = Vec::new();
        for samples in input.chunks(38) {
            let mut buf = AudioBuffer::new(samples.to_vec());
            split.apply(&mut buf);
            windows.extend(buf.samples);
        }
        assert_eq!(windows, full.samples);
    }
}
