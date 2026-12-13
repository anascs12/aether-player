//! The presenter: called by the UI on every repaint to pick the picture to
//! show now (audio-master scheduling, late-frame dropping) and to render
//! the subtitle overlay for the current instant.

use crate::frame::VideoFrame;
use crate::queue::lock;
use crate::session::Shared;
use crate::subs::{SubtitleOverlay, render_shared};
use aether_core::clock::{FrameDecision, schedule_frame};
use aether_core::time::MediaTime;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What to draw for this repaint.
#[derive(Debug, Clone, Default)]
pub struct FrameUpdate {
    /// The picture to show (cover art for audio files), if any.
    pub frame: Option<Arc<VideoFrame>>,
    /// Repaint again after this long (`None`: nothing scheduled).
    pub next_wake: Option<Duration>,
    /// Current master-clock time.
    pub position: Option<MediaTime>,
    /// The clock is running (playing and not buffering).
    pub running: bool,
}

#[derive(Default)]
struct State {
    session: Option<Arc<Shared>>,
    current: Option<Arc<VideoFrame>>,
}

/// Shared between the engine (which installs sessions) and the UI thread.
#[derive(Default)]
pub struct Presenter {
    state: Mutex<State>,
}

impl std::fmt::Debug for Presenter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Presenter")
    }
}

impl Presenter {
    pub(crate) fn set_session(&self, sh: Option<Arc<Shared>>) {
        let mut st = lock(&self.state);
        st.session = sh;
        st.current = None;
    }

    /// Chooses the frame to display at `now`.
    pub fn update(&self, now: Instant) -> FrameUpdate {
        let mut st = lock(&self.state);
        let Some(sh) = st.session.clone() else {
            return FrameUpdate::default();
        };
        let serial = sh.serial();
        let out = sh.output();
        let (clock, running, speed) = {
            let mut c = lock(&sh.clock);
            (c.get(out.as_deref(), now), c.is_running(), c.speed())
        };
        let mut wake = None;
        loop {
            let (a, b) = sh.frames.peek2();
            let Some(a) = a else { break };
            if a.serial != serial {
                sh.frames.pop();
                continue;
            }
            // The first picture after opening or seeking is shown at once,
            // so a paused seek updates the image.
            if st.current.as_ref().is_none_or(|c| c.serial != serial) {
                st.current = sh.frames.pop();
                sh.counters.frames_presented.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            let next = b.filter(|b| b.serial == serial).map(|b| b.pts);
            match schedule_frame(a.pts, next, clock, speed) {
                FrameDecision::Present => {
                    st.current = sh.frames.pop();
                    sh.counters.frames_presented.fetch_add(1, Ordering::Relaxed);
                }
                FrameDecision::Drop => {
                    sh.frames.pop();
                    sh.counters.frames_dropped.fetch_add(1, Ordering::Relaxed);
                }
                FrameDecision::Wait(d) => {
                    if running {
                        wake = Some(d.to_duration());
                    }
                    break;
                }
            }
        }
        if running && wake.is_none() {
            // Waiting for the decoder (or audio-only): poll at display rate.
            wake = Some(Duration::from_millis(if sh.video_stream.is_some() {
                4
            } else {
                100
            }));
        }
        let frame = st.current.clone().or_else(|| sh.cover.clone());
        FrameUpdate {
            frame,
            next_wake: wake,
            position: Some(clock),
            running,
        }
    }

    /// Advances to the next decoded picture (frame stepping); returns its time.
    pub(crate) fn step(&self) -> Option<MediaTime> {
        let sh = lock(&self.state).session.clone()?;
        let serial = sh.serial();
        let deadline = Instant::now() + Duration::from_millis(500);
        // Not holding the state lock while waiting keeps the UI responsive.
        let f = loop {
            match sh.frames.pop() {
                Some(f) if f.serial == serial => break f,
                Some(_) => continue,
                None if Instant::now() < deadline && !sh.aborted() => {
                    // The decoder refills the queue within a few ms.
                    std::thread::sleep(Duration::from_millis(2));
                }
                None => return None,
            }
        };
        let pts = f.pts;
        lock(&self.state).current = Some(f);
        sh.counters.frames_presented.fetch_add(1, Ordering::Relaxed);
        Some(pts)
    }

    /// The picture currently shown (for screenshots).
    pub fn current_frame(&self) -> Option<Arc<VideoFrame>> {
        let st = lock(&self.state);
        st.current
            .clone()
            .or_else(|| st.session.as_ref().and_then(|s| s.cover.clone()))
    }

    /// Subtitle overlay at the current time for a video area of `canvas`
    /// physical pixels.
    pub fn subtitles(&self, canvas: (u32, u32)) -> Option<Arc<SubtitleOverlay>> {
        let sh = lock(&self.state).session.clone()?;
        let out = sh.output();
        let now = lock(&sh.clock).get(out.as_deref(), Instant::now());
        let delay = MediaTime::from_micros(sh.sub_delay_us.load(Ordering::Relaxed));
        render_shared(&sh.subs, now - delay, canvas)
    }
}
