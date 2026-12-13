//! Playback clocks.
//!
//! The engine uses the audio output as master clock when audio is playing
//! (see `aether-audio`); [`SystemClock`] is the fallback master for video-only
//! media and the reference for the audio clock's extrapolation. All methods
//! take `now` explicitly so the clock is deterministic under test.

use crate::time::MediaTime;
use std::time::Instant;

/// A media clock driven by the monotonic system clock, with pause and speed.
#[derive(Debug, Clone)]
pub struct SystemClock {
    anchor_media: MediaTime,
    anchor_at: Instant,
    speed: f64,
    paused: bool,
}

impl SystemClock {
    pub fn new(start: MediaTime, now: Instant) -> Self {
        Self {
            anchor_media: start,
            anchor_at: now,
            speed: 1.0,
            paused: true,
        }
    }

    pub fn get(&self, now: Instant) -> MediaTime {
        if self.paused {
            return self.anchor_media;
        }
        let elapsed = now.saturating_duration_since(self.anchor_at);
        self.anchor_media + MediaTime::from_duration(elapsed).mul_f64(self.speed)
    }

    pub fn set(&mut self, t: MediaTime, now: Instant) {
        self.anchor_media = t;
        self.anchor_at = now;
    }

    pub fn pause(&mut self, now: Instant) {
        if !self.paused {
            self.anchor_media = self.get(now);
            self.anchor_at = now;
            self.paused = true;
        }
    }

    pub fn resume(&mut self, now: Instant) {
        if self.paused {
            self.anchor_at = now;
            self.paused = false;
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn speed(&self) -> f64 {
        self.speed
    }

    /// Changes speed without a discontinuity in the reported time.
    pub fn set_speed(&mut self, speed: f64, now: Instant) {
        let speed = if speed.is_finite() {
            speed.clamp(0.01, 16.0)
        } else {
            1.0
        };
        self.anchor_media = self.get(now);
        self.anchor_at = now;
        self.speed = speed;
    }
}

/// Decides what to do with a video frame given the master clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameDecision {
    /// Not due yet; wait this long (already scaled by speed) before showing.
    Wait(MediaTime),
    /// Due now: present it.
    Present,
    /// Too late and a newer frame is available: drop it.
    Drop,
}

/// Classic audio-master frame scheduling: present a frame when its pts is at
/// or behind the clock; drop it if the *next* frame is also already due
/// (i.e. we are more than one frame late).
pub fn schedule_frame(
    pts: MediaTime,
    next_pts: Option<MediaTime>,
    clock: MediaTime,
    speed: f64,
) -> FrameDecision {
    // Tolerance: present slightly early frames rather than waking up for <2 ms.
    const EARLY_TOLERANCE: MediaTime = MediaTime::from_micros(2_000);
    let diff = pts - clock;
    if diff > EARLY_TOLERANCE {
        let speed = if speed > 0.0 { speed } else { 1.0 };
        return FrameDecision::Wait(diff.mul_f64(1.0 / speed));
    }
    match next_pts {
        Some(n) if n <= clock => FrameDecision::Drop,
        _ => FrameDecision::Present,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn system_clock_runs_pauses_and_scales() {
        let t0 = Instant::now();
        let mut c = SystemClock::new(MediaTime::ZERO, t0);
        assert_eq!(
            c.get(t0 + Duration::from_secs(1)),
            MediaTime::ZERO,
            "starts paused"
        );
        c.resume(t0);
        assert_eq!(
            c.get(t0 + Duration::from_secs(2)),
            MediaTime::from_millis(2000)
        );
        c.pause(t0 + Duration::from_secs(2));
        assert_eq!(
            c.get(t0 + Duration::from_secs(10)),
            MediaTime::from_millis(2000)
        );
        c.resume(t0 + Duration::from_secs(10));
        c.set_speed(2.0, t0 + Duration::from_secs(10));
        assert_eq!(
            c.get(t0 + Duration::from_secs(11)),
            MediaTime::from_millis(4000)
        );
        c.set(MediaTime::from_millis(500), t0 + Duration::from_secs(11));
        assert_eq!(
            c.get(t0 + Duration::from_secs(12)),
            MediaTime::from_millis(2500)
        );
    }

    #[test]
    fn speed_is_sanitised() {
        let t0 = Instant::now();
        let mut c = SystemClock::new(MediaTime::ZERO, t0);
        c.set_speed(f64::NAN, t0);
        assert_eq!(c.speed(), 1.0);
        c.set_speed(1000.0, t0);
        assert_eq!(c.speed(), 16.0);
    }

    #[test]
    fn frame_scheduling() {
        let ms = MediaTime::from_millis;
        assert_eq!(
            schedule_frame(ms(100), Some(ms(140)), ms(60), 1.0),
            FrameDecision::Wait(ms(40))
        );
        assert_eq!(
            schedule_frame(ms(100), Some(ms(140)), ms(60), 2.0),
            FrameDecision::Wait(ms(20))
        );
        assert_eq!(
            schedule_frame(ms(100), Some(ms(140)), ms(101), 1.0),
            FrameDecision::Present
        );
        assert_eq!(
            schedule_frame(ms(100), Some(ms(140)), ms(150), 1.0),
            FrameDecision::Drop
        );
        assert_eq!(
            schedule_frame(ms(100), None, ms(500), 1.0),
            FrameDecision::Present
        );
        // within early tolerance
        assert_eq!(
            schedule_frame(ms(100), None, ms(99), 1.0),
            FrameDecision::Present
        );
    }
}
