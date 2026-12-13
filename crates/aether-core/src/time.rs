//! Media time arithmetic and formatting.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::ops::{Add, AddAssign, Neg, Sub, SubAssign};
use std::time::Duration;

/// A signed media timestamp or duration with microsecond precision.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct MediaTime(i64);

impl MediaTime {
    pub const ZERO: Self = Self(0);
    pub const MAX: Self = Self(i64::MAX);
    pub const MIN: Self = Self(i64::MIN + 1);

    pub const fn from_micros(us: i64) -> Self {
        Self(us)
    }
    pub const fn from_millis(ms: i64) -> Self {
        Self(ms.saturating_mul(1000))
    }
    pub fn from_secs_f64(s: f64) -> Self {
        if !s.is_finite() {
            return Self::ZERO;
        }
        Self(
            (s * 1_000_000.0)
                .round()
                .clamp(i64::MIN as f64 + 1.0, i64::MAX as f64) as i64,
        )
    }
    pub const fn as_micros(self) -> i64 {
        self.0
    }
    pub const fn as_millis(self) -> i64 {
        self.0 / 1000
    }
    pub fn as_secs_f64(self) -> f64 {
        self.0 as f64 / 1_000_000.0
    }
    pub fn abs(self) -> Self {
        Self(self.0.saturating_abs())
    }
    pub fn clamp_to(self, lo: Self, hi: Self) -> Self {
        if hi < lo {
            lo
        } else {
            Self(self.0.clamp(lo.0, hi.0))
        }
    }
    pub fn to_duration(self) -> Duration {
        Duration::from_micros(self.0.max(0) as u64)
    }
    pub fn from_duration(d: Duration) -> Self {
        Self(d.as_micros().min(i64::MAX as u128) as i64)
    }
    pub fn mul_f64(self, k: f64) -> Self {
        Self::from_micros((self.0 as f64 * k).round() as i64)
    }

    /// Formats as `M:SS` or `H:MM:SS` (negative values get a leading `-`).
    pub fn clock(self) -> String {
        self.clock_with_hours(false)
    }

    /// Formats with hours if `force_hours` or the value is at least one hour.
    pub fn clock_with_hours(self, force_hours: bool) -> String {
        let neg = self.0 < 0;
        let total = self.0.unsigned_abs() / 1_000_000;
        let (h, m, s) = (total / 3600, (total / 60) % 60, total % 60);
        let sign = if neg { "-" } else { "" };
        if h > 0 || force_hours {
            format!("{sign}{h}:{m:02}:{s:02}")
        } else {
            format!("{sign}{m}:{s:02}")
        }
    }

    /// Formats as `HH:MM:SS.mmm` (used for subtitle/statistics displays).
    pub fn precise(self) -> String {
        let neg = self.0 < 0;
        let us = self.0.unsigned_abs();
        let ms = (us / 1000) % 1000;
        let total = us / 1_000_000;
        format!(
            "{}{:02}:{:02}:{:02}.{:03}",
            if neg { "-" } else { "" },
            total / 3600,
            (total / 60) % 60,
            total % 60,
            ms
        )
    }

    /// Parses `SS`, `M:SS`, `H:MM:SS` with optional `.fraction` (used by "Go to time").
    pub fn parse_clock(s: &str) -> Option<Self> {
        let s = s.trim();
        if s.is_empty() {
            return None;
        }
        let (neg, s) = s.strip_prefix('-').map_or((false, s), |r| (true, r));
        let parts: Vec<&str> = s.split(':').collect();
        if parts.len() > 3 {
            return None;
        }
        let mut secs = 0f64;
        for (i, p) in parts.iter().enumerate() {
            let last = i == parts.len() - 1;
            let v: f64 = if last {
                p.parse().ok()?
            } else {
                p.parse::<u64>().ok()? as f64
            };
            if !v.is_finite() || v < 0.0 || (i > 0 && v >= 60.0) {
                return None;
            }
            secs = secs * 60.0 + v;
        }
        let t = Self::from_secs_f64(secs);
        Some(if neg { -t } else { t })
    }
}

impl fmt::Display for MediaTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.clock())
    }
}

impl Add for MediaTime {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self(self.0.saturating_add(o.0))
    }
}
impl Sub for MediaTime {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self(self.0.saturating_sub(o.0))
    }
}
impl AddAssign for MediaTime {
    fn add_assign(&mut self, o: Self) {
        *self = *self + o;
    }
}
impl SubAssign for MediaTime {
    fn sub_assign(&mut self, o: Self) {
        *self = *self - o;
    }
}
impl Neg for MediaTime {
    type Output = Self;
    fn neg(self) -> Self {
        Self(self.0.saturating_neg())
    }
}

/// Human-readable byte count ("1.4 GB").
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1000.0 && u < UNITS.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    if u == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

/// Human-readable bit rate ("4.2 Mb/s").
pub fn format_bitrate(bps: u64) -> String {
    if bps >= 1_000_000 {
        format!("{:.1} Mb/s", bps as f64 / 1e6)
    } else if bps >= 1_000 {
        format!("{:.0} kb/s", bps as f64 / 1e3)
    } else {
        format!("{bps} b/s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_formatting() {
        assert_eq!(MediaTime::from_millis(0).clock(), "0:00");
        assert_eq!(MediaTime::from_millis(61_500).clock(), "1:01");
        assert_eq!(MediaTime::from_millis(3_723_000).clock(), "1:02:03");
        assert_eq!(MediaTime::from_millis(-5_000).clock(), "-0:05");
        assert_eq!(
            MediaTime::from_millis(65_000).clock_with_hours(true),
            "0:01:05"
        );
        assert_eq!(MediaTime::from_millis(3_723_456).precise(), "01:02:03.456");
    }

    #[test]
    fn clock_parsing() {
        assert_eq!(
            MediaTime::parse_clock("90"),
            Some(MediaTime::from_millis(90_000))
        );
        assert_eq!(
            MediaTime::parse_clock("1:30"),
            Some(MediaTime::from_millis(90_000))
        );
        assert_eq!(
            MediaTime::parse_clock("1:02:03.5"),
            Some(MediaTime::from_millis(3_723_500))
        );
        assert_eq!(
            MediaTime::parse_clock("-0:05"),
            Some(MediaTime::from_millis(-5000))
        );
        assert_eq!(MediaTime::parse_clock("1:75"), None);
        assert_eq!(MediaTime::parse_clock("a:b"), None);
        assert_eq!(MediaTime::parse_clock(""), None);
        assert_eq!(MediaTime::parse_clock("1:2:3:4"), None);
    }

    #[test]
    fn arithmetic_saturates() {
        assert_eq!(MediaTime::MAX + MediaTime::from_micros(1), MediaTime::MAX);
        assert_eq!(MediaTime::from_secs_f64(f64::NAN), MediaTime::ZERO);
        let t = MediaTime::from_millis(10_000);
        assert_eq!(
            t.clamp_to(MediaTime::ZERO, MediaTime::from_millis(5000)),
            MediaTime::from_millis(5000)
        );
        assert_eq!(t.mul_f64(1.5), MediaTime::from_millis(15_000));
    }

    #[test]
    fn human_units() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1_400_000_000), "1.4 GB");
        assert_eq!(format_bitrate(4_200_000), "4.2 Mb/s");
        assert_eq!(format_bitrate(128_000), "128 kb/s");
    }
}
