//! Desktop integration: publishing "now playing" state to the operating
//! system (so media keys, lock-screen and shell media widgets work) and
//! keeping the display awake while a video plays.
//!
//! Implemented on Linux over D-Bus (MPRIS 2.2 and
//! `org.freedesktop.ScreenSaver`). On other platforms these are no-ops for
//! now; see `docs/KNOWN_ISSUES.md`.
//!
//! All D-Bus traffic happens on worker threads fed by bounded channels, so a
//! slow or missing session bus can never stall the interface.

#[cfg(target_os = "linux")]
mod linux;

use eframe::egui;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::Instant;

/// A request coming from the OS (media keys, shell widgets, `playerctl`…).
/// Only the Linux backend sends these so far.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug, Clone, PartialEq)]
pub enum Remote {
    Play,
    Pause,
    Toggle,
    Stop,
    Next,
    Previous,
    /// Relative seek in microseconds.
    SeekBy(i64),
    /// Absolute position in microseconds within the current track.
    SetPosition(i64),
    Volume(f64),
    Rate(f64),
    OpenUri(String),
    Raise,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Status {
    #[default]
    Stopped,
    Playing,
    Paused,
}

/// Everything the OS is told about the current item.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NowPlaying {
    pub status: Status,
    /// Changes whenever a different item is opened.
    pub track: u64,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    /// `file://` or network URL of the item.
    pub url: Option<String>,
    pub length_us: Option<i64>,
    pub position_us: i64,
    pub rate: f64,
    pub volume: f64,
    pub can_next: bool,
    pub can_previous: bool,
    pub can_seek: bool,
}

impl NowPlaying {
    /// Whether `other` differs in anything but the (continuously moving)
    /// position.
    fn differs_besides_position(&self, other: &Self) -> bool {
        let mut a = self.clone();
        a.position_us = other.position_us;
        a != *other
    }
}

/// Capacity of the OS → app request queue; extra requests are dropped.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const REMOTE_QUEUE: usize = 32;
/// A position jump larger than this (vs. the extrapolated clock) is
/// reported to the OS as a seek.
const SEEK_THRESHOLD_US: i64 = 1_500_000;
/// The same while paused, when the position should not move at all.
const PAUSED_SEEK_THRESHOLD_US: i64 = 100_000;

/// Owner of the integration workers.
pub struct System {
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    ctx: egui::Context,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    tx: SyncSender<Remote>,
    rx: Receiver<Remote>,
    #[cfg(target_os = "linux")]
    mpris: Option<linux::Mpris>,
    #[cfg(target_os = "linux")]
    inhibitor: Option<linux::Inhibitor>,
    last: Option<(NowPlaying, Instant)>,
    inhibiting: bool,
}

impl std::fmt::Debug for System {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("System")
            .field("media_controls", &self.media_controls_active())
            .field("inhibiting", &self.inhibiting)
            .finish()
    }
}

impl System {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, rx) = sync_channel(REMOTE_QUEUE);
        Self {
            ctx,
            tx,
            rx,
            #[cfg(target_os = "linux")]
            mpris: None,
            #[cfg(target_os = "linux")]
            inhibitor: None,
            last: None,
            inhibiting: false,
        }
    }

    /// Starts or stops publishing to the OS media controls.
    pub fn set_media_controls(&mut self, on: bool) {
        #[cfg(target_os = "linux")]
        {
            if on && self.mpris.is_none() {
                let ctx = self.ctx.clone();
                let tx = self.tx.clone();
                let sink = move |r: Remote| {
                    if let Err(std::sync::mpsc::TrySendError::Full(r)) = tx.try_send(r) {
                        tracing::debug!("media control request dropped (queue full): {r:?}");
                    }
                    ctx.request_repaint();
                };
                self.mpris = linux::Mpris::spawn(Box::new(sink));
                self.last = None;
            } else if !on {
                self.mpris = None;
            }
        }
        #[cfg(not(target_os = "linux"))]
        let _ = on;
    }

    pub fn media_controls_active(&self) -> bool {
        #[cfg(target_os = "linux")]
        return self.mpris.is_some();
        #[cfg(not(target_os = "linux"))]
        return false;
    }

    /// Tells the OS about the current state; cheap to call every frame (only
    /// changes are sent).
    pub fn publish(&mut self, np: &NowPlaying) {
        if !self.media_controls_active() {
            return;
        }
        let now = Instant::now();
        let (changed, seeked) = match &self.last {
            None => (true, false),
            Some((prev, at)) => {
                let expected = if prev.status == Status::Playing {
                    prev.position_us
                        + (now.duration_since(*at).as_micros() as f64 * prev.rate) as i64
                } else {
                    prev.position_us
                };
                // While paused the clock is exact, so any move is a seek.
                let threshold = if prev.status == Status::Playing {
                    SEEK_THRESHOLD_US
                } else {
                    PAUSED_SEEK_THRESHOLD_US
                };
                let jumped = (np.position_us - expected).abs() > threshold;
                let seeked = jumped && prev.track == np.track;
                (prev.differs_besides_position(np) || jumped, seeked)
            }
        };
        if !changed {
            return;
        }
        #[cfg(target_os = "linux")]
        if let Some(m) = &self.mpris
            && !m.update(np.clone(), seeked)
        {
            // Queue full: try again next frame rather than losing the update.
            return;
        }
        #[cfg(not(target_os = "linux"))]
        let _ = seeked;
        self.last = Some((np.clone(), now));
    }

    /// Requests (or releases) the screensaver inhibition.
    pub fn set_inhibit(&mut self, on: bool) {
        if on == self.inhibiting {
            return;
        }
        #[cfg(target_os = "linux")]
        {
            if self.inhibitor.is_none() && on {
                self.inhibitor = linux::Inhibitor::spawn();
            }
            if let Some(i) = &self.inhibitor
                && !i.set(on)
            {
                return; // queue full: retry next frame
            }
        }
        self.inhibiting = on;
    }

    /// Next pending request from the OS, if any.
    pub fn poll(&self) -> Option<Remote> {
        self.rx.try_recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn position_alone_is_not_a_change() {
        let a = NowPlaying {
            position_us: 1,
            title: Some("x".into()),
            ..Default::default()
        };
        let mut b = a.clone();
        b.position_us = 9_000_000;
        assert!(!a.differs_besides_position(&b));
        b.status = Status::Playing;
        assert!(a.differs_besides_position(&b));
    }
}
