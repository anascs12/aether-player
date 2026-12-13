//! The master clock: audio when it is playing, otherwise a system clock.
//!
//! Audio is master (as in VLC and ffplay's default): video frames are
//! scheduled against the time the listener currently hears. The system
//! clock is re-anchored to the audio clock on every read, so when audio ends
//! early, is disabled, or the device fails, timing continues seamlessly.

use aether_audio::AudioOutput;
use aether_core::clock::SystemClock;
use aether_core::time::MediaTime;
use std::time::Instant;

#[derive(Debug)]
pub(crate) struct MasterClock {
    sys: SystemClock,
    /// Audio is selected, an output exists, and it has not drained at EOF.
    pub audio_active: bool,
    /// Positive values make audio play later relative to video.
    pub audio_delay: MediaTime,
}

impl MasterClock {
    pub(crate) fn new(start: MediaTime, now: Instant) -> Self {
        Self {
            sys: SystemClock::new(start, now),
            audio_active: false,
            audio_delay: MediaTime::ZERO,
        }
    }

    /// Current presentation time for video.
    pub(crate) fn get(&mut self, audio: Option<&AudioOutput>, now: Instant) -> MediaTime {
        if self.audio_active
            && let Some(out) = audio
            && let Some(t) = out.clock(now)
        {
            // Audio heard now belongs to media time `t`; with a positive
            // delay that sound is late, so video must be ahead by the delay.
            let t = t + self.audio_delay;
            if (t - self.sys.get(now)).abs() > MediaTime::from_micros(500) {
                self.sys.set(t, now);
            }
            return t;
        }
        self.sys.get(now)
    }

    /// Jumps to `t` (after a seek), keeping the paused/running state.
    pub(crate) fn set(&mut self, t: MediaTime, now: Instant) {
        self.sys.set(t, now);
    }

    pub(crate) fn pause(&mut self, audio: Option<&AudioOutput>, now: Instant) {
        let t = self.get(audio, now);
        self.sys.set(t, now);
        self.sys.pause(now);
    }

    pub(crate) fn resume(&mut self, now: Instant) {
        self.sys.resume(now);
    }

    pub(crate) fn is_running(&self) -> bool {
        !self.sys.is_paused()
    }

    pub(crate) fn set_speed(&mut self, speed: f64, now: Instant) {
        self.sys.set_speed(speed, now);
    }

    pub(crate) fn speed(&self) -> f64 {
        self.sys.speed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn falls_back_to_system_clock_and_respects_pause() {
        let t0 = Instant::now();
        let mut c = MasterClock::new(MediaTime::from_millis(1000), t0);
        c.audio_active = true; // but no output: must use the system clock
        assert_eq!(
            c.get(None, t0 + Duration::from_secs(5)),
            MediaTime::from_millis(1000),
            "starts paused"
        );
        c.resume(t0);
        assert_eq!(
            c.get(None, t0 + Duration::from_millis(500)),
            MediaTime::from_millis(1500)
        );
        c.pause(None, t0 + Duration::from_millis(500));
        assert!(!c.is_running());
        assert_eq!(
            c.get(None, t0 + Duration::from_secs(9)),
            MediaTime::from_millis(1500)
        );
        c.set(MediaTime::from_millis(42), t0);
        assert_eq!(
            c.get(None, t0 + Duration::from_secs(9)),
            MediaTime::from_millis(42)
        );
    }
}
