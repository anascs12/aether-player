//! Producer-side audio DSP on interleaved `f32`: 10-band equaliser, pre-amp
//! and ReplayGain, balance, channel modes and loudness normalisation.
//!
//! Runs on the audio decode thread (not the device callback), so parameter
//! changes become audible after the ring-buffer latency (~150 ms). Volume is
//! applied in the callback instead so it reacts immediately.

use aether_core::player::{AudioDsp, ChannelMode};
use aether_core::settings::EQ_FREQUENCIES;

/// RBJ "Audio EQ Cookbook" peaking biquad, transposed direct form II.
#[derive(Debug, Clone, Copy, Default)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    fn peaking(rate: f32, freq: f32, q: f32, gain_db: f32) -> Option<Self> {
        if gain_db.abs() < 0.01 || freq >= rate * 0.45 {
            return None;
        }
        let a = 10f32.powf(gain_db / 40.0);
        let w0 = std::f32::consts::TAU * freq / rate;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha / a;
        Some(Self {
            b0: (1.0 + alpha * a) / a0,
            b1: (-2.0 * cos) / a0,
            b2: (1.0 - alpha * a) / a0,
            a1: (-2.0 * cos) / a0,
            a2: (1.0 - alpha / a) / a0,
            z1: 0.0,
            z2: 0.0,
        })
    }

    #[inline]
    fn run(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

fn db_to_gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// Slow automatic gain control aiming at a constant short-term loudness.
#[derive(Debug, Clone)]
struct Normalizer {
    /// Exponentially averaged mean square.
    ms: f32,
    gain: f32,
    ms_coef: f32,
    gain_coef: f32,
}

impl Normalizer {
    const TARGET_RMS: f32 = 0.1; // about -20 dBFS
    const MAX_GAIN: f32 = 4.0; // +12 dB
    const MIN_GAIN: f32 = 0.25; // -12 dB
    const GATE: f32 = 1e-5; // below -50 dBFS: hold gain (silence)

    fn new(rate: f32) -> Self {
        Self {
            ms: Self::TARGET_RMS * Self::TARGET_RMS,
            gain: 1.0,
            ms_coef: (-1.0 / (0.4 * rate)).exp(),
            gain_coef: (-1.0 / (1.5 * rate)).exp(),
        }
    }

    fn process(&mut self, buf: &mut [f32], channels: usize) {
        for frame in buf.chunks_exact_mut(channels) {
            let p = frame.iter().map(|s| s * s).sum::<f32>() / channels as f32;
            self.ms = self.ms_coef * self.ms + (1.0 - self.ms_coef) * p;
            if self.ms > Self::GATE {
                let want =
                    (Self::TARGET_RMS / self.ms.sqrt()).clamp(Self::MIN_GAIN, Self::MAX_GAIN);
                self.gain = self.gain_coef * self.gain + (1.0 - self.gain_coef) * want;
            }
            for s in frame {
                *s *= self.gain;
            }
        }
    }
}

/// Soft limiter: transparent below 0.9, smoothly saturating towards ±1.
#[inline]
pub fn soft_clip(x: f32) -> f32 {
    const K: f32 = 0.9;
    let a = x.abs();
    if a <= K {
        x
    } else {
        let over = (a - K) / (1.0 - K);
        x.signum() * (K + (1.0 - K) * over.tanh())
    }
}

#[derive(Debug, Clone)]
pub struct Dsp {
    rate: f32,
    channels: usize,
    params: AudioDsp,
    /// Per channel, the active (non-flat) bands.
    eq: Vec<Vec<Biquad>>,
    gain: f32,
    normalizer: Normalizer,
}

impl Dsp {
    pub fn new(rate: u32, channels: usize, params: AudioDsp) -> Self {
        let mut d = Self {
            rate: rate as f32,
            channels: channels.max(1),
            params: AudioDsp::default(),
            eq: Vec::new(),
            gain: 1.0,
            normalizer: Normalizer::new(rate as f32),
        };
        d.set_params(params);
        d
    }

    pub fn params(&self) -> &AudioDsp {
        &self.params
    }

    pub fn set_params(&mut self, p: AudioDsp) {
        let eq_changed = p.eq_enabled != self.params.eq_enabled
            || p.eq_bands != self.params.eq_bands
            || self.eq.is_empty();
        if eq_changed {
            let bands: Vec<Biquad> = if p.eq_enabled {
                EQ_FREQUENCIES
                    .iter()
                    .zip(p.eq_bands.iter())
                    .filter_map(|(&f, &g)| {
                        Biquad::peaking(self.rate, f, 1.41, g.clamp(-12.0, 12.0))
                    })
                    .collect()
            } else {
                Vec::new()
            };
            self.eq = vec![bands; self.channels];
        }
        let preamp = if p.eq_enabled { p.eq_preamp } else { 0.0 };
        self.gain = db_to_gain((preamp + p.replaygain_db).clamp(-24.0, 24.0));
        if p.normalize && !self.params.normalize {
            self.normalizer = Normalizer::new(self.rate);
        }
        self.params = p;
    }

    /// Clears filter state (after a seek) so stale history doesn't click.
    pub fn reset(&mut self) {
        for ch in &mut self.eq {
            for b in ch {
                b.z1 = 0.0;
                b.z2 = 0.0;
            }
        }
    }

    pub fn is_identity(&self) -> bool {
        self.eq.iter().all(Vec::is_empty)
            && self.gain == 1.0
            && !self.params.normalize
            && self.params.balance == 0.0
            && self.params.channel_mode == ChannelMode::Stereo
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        if self.is_identity() {
            return;
        }
        let ch = self.channels;
        if self.gain != 1.0 {
            for s in buf.iter_mut() {
                *s *= self.gain;
            }
        }
        if self.eq.iter().any(|b| !b.is_empty()) {
            for frame in buf.chunks_exact_mut(ch) {
                for (c, s) in frame.iter_mut().enumerate() {
                    let mut v = *s;
                    for b in &mut self.eq[c] {
                        v = b.run(v);
                    }
                    *s = v;
                }
            }
        }
        if ch >= 2 {
            let bal = self.params.balance.clamp(-1.0, 1.0);
            let (gl, gr) = ((1.0 - bal).min(1.0), (1.0 + bal).min(1.0));
            let mode = self.params.channel_mode;
            for frame in buf.chunks_exact_mut(ch) {
                let (l, r) = (frame[0], frame[1]);
                let (nl, nr) = match mode {
                    ChannelMode::Stereo => (l, r),
                    ChannelMode::Mono => {
                        let m = 0.5 * (l + r);
                        (m, m)
                    }
                    ChannelMode::Swap => (r, l),
                    ChannelMode::Left => (l, l),
                    ChannelMode::Right => (r, r),
                };
                frame[0] = nl * gl;
                frame[1] = nr * gr;
            }
        }
        if self.params.normalize {
            self.normalizer.process(buf, ch);
        }
        if self.gain > 1.0 || self.params.normalize || self.eq.iter().any(|b| !b.is_empty()) {
            for s in buf.iter_mut() {
                *s = soft_clip(*s);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: f32, freq: f32, n: usize, ch: usize) -> Vec<f32> {
        (0..n)
            .flat_map(|i| {
                std::iter::repeat_n(
                    (std::f32::consts::TAU * freq * i as f32 / rate).sin() * 0.25,
                    ch,
                )
            })
            .collect()
    }

    fn rms(buf: &[f32]) -> f32 {
        (buf.iter().map(|s| s * s).sum::<f32>() / buf.len() as f32).sqrt()
    }

    #[test]
    fn flat_settings_are_bit_exact() {
        let mut d = Dsp::new(48_000, 2, AudioDsp::default());
        assert!(d.is_identity());
        let input = sine(48_000.0, 440.0, 1000, 2);
        let mut buf = input.clone();
        d.process(&mut buf);
        assert_eq!(buf, input);
    }

    #[test]
    fn eq_boosts_and_cuts_the_right_band() {
        let mut p = AudioDsp {
            eq_enabled: true,
            ..Default::default()
        };
        p.eq_bands[5] = 12.0; // 1 kHz
        let mut d = Dsp::new(48_000, 1, p.clone());
        let mut on = sine(48_000.0, 1000.0, 48_000, 1);
        let base = rms(&on);
        d.process(&mut on);
        let boosted = rms(&on[24_000..]);
        assert!(
            boosted > base * 2.0,
            "1 kHz should be boosted (~+12 dB): {boosted} vs {base}"
        );

        let mut d = Dsp::new(48_000, 1, p);
        let mut off = sine(48_000.0, 60.0, 48_000, 1);
        let base = rms(&off);
        d.process(&mut off);
        let r = rms(&off[24_000..]) / base;
        assert!(
            (0.85..1.25).contains(&r),
            "60 Hz should be ~unchanged, ratio {r}"
        );
    }

    #[test]
    fn balance_and_channel_modes() {
        let mut d = Dsp::new(
            48_000,
            2,
            AudioDsp {
                balance: 1.0,
                ..Default::default()
            },
        );
        let mut buf = vec![0.5, 0.25];
        d.process(&mut buf);
        assert_eq!(buf, vec![0.0, 0.25]);
        let mut d = Dsp::new(
            48_000,
            2,
            AudioDsp {
                channel_mode: ChannelMode::Mono,
                ..Default::default()
            },
        );
        let mut buf = vec![0.5, 0.25];
        d.process(&mut buf);
        assert_eq!(buf, vec![0.375, 0.375]);
        let mut d = Dsp::new(
            48_000,
            2,
            AudioDsp {
                channel_mode: ChannelMode::Swap,
                ..Default::default()
            },
        );
        let mut buf = vec![0.5, 0.25];
        d.process(&mut buf);
        assert_eq!(buf, vec![0.25, 0.5]);
    }

    #[test]
    fn normalizer_raises_quiet_audio_and_never_clips() {
        let mut d = Dsp::new(
            48_000,
            1,
            AudioDsp {
                normalize: true,
                ..Default::default()
            },
        );
        let mut quiet: Vec<f32> = sine(48_000.0, 440.0, 48_000 * 4, 1)
            .iter()
            .map(|s| s * 0.1)
            .collect();
        let before = rms(&quiet);
        d.process(&mut quiet);
        let after = rms(&quiet[48_000 * 3..]);
        assert!(
            after > before * 2.0,
            "quiet audio should be raised: {after} vs {before}"
        );
        assert!(quiet.iter().all(|s| s.abs() <= 1.0));
    }

    #[test]
    fn soft_clip_is_bounded_and_transparent_below_knee() {
        assert_eq!(soft_clip(0.5), 0.5);
        assert!(soft_clip(10.0) <= 1.0 && soft_clip(10.0) > 0.99);
        assert!(soft_clip(-10.0) >= -1.0);
    }
}
