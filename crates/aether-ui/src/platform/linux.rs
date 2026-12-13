//! Linux desktop integration over the D-Bus session bus.
//!
//! * MPRIS 2.2 (`org.mpris.MediaPlayer2` + `.Player`): GNOME/KDE media
//!   widgets, media keys handled by the desktop, `playerctl`.
//!   Spec: <https://specifications.freedesktop.org/mpris-spec/2.2/>
//! * `org.freedesktop.ScreenSaver.Inhibit`: keeps the display awake.
//!
//! Each runs on its own thread that blocks on a bounded channel (no polling);
//! D-Bus method handlers run on zbus's internal executor and forward requests
//! through the [`Sink`] callback.

use super::{NowPlaying, Remote, Status};
use aether_core::{APP_ID, APP_NAME};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::thread;
use std::time::{Duration, Instant};
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, Value};
use zbus::{block_on, blocking::connection, interface};

/// Receives requests from the OS. Must not block.
pub type Sink = Box<dyn Fn(Remote) + Send + Sync>;

const PATH: &str = "/org/mpris/MediaPlayer2";
const BUS_NAME: &str = "org.mpris.MediaPlayer2.aether";
const CALL_TIMEOUT: Duration = Duration::from_secs(5);
const MIN_RATE: f64 = 0.25;
const MAX_RATE: f64 = 4.0;

fn track_path(track: u64) -> String {
    format!("/io/github/anascs12/Aether/track/{track}")
}

// -- MPRIS ------------------------------------------------------------------

struct Root {
    sink: Arc<Sink>,
}

#[interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) {
        (self.sink)(Remote::Raise);
    }

    fn quit(&self) {
        (self.sink)(Remote::Quit);
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn can_quit(&self) -> bool {
        true
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn can_raise(&self) -> bool {
        true
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn has_track_list(&self) -> bool {
        false
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn identity(&self) -> &str {
        APP_NAME
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn desktop_entry(&self) -> &str {
        APP_ID
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn supported_uri_schemes(&self) -> Vec<&str> {
        vec!["file", "http", "https", "rtsp", "rtmp", "udp", "rtp"]
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn supported_mime_types(&self) -> Vec<&str> {
        Vec::new()
    }
}

struct Player {
    sink: Arc<Sink>,
    np: NowPlaying,
    /// When `np.position_us` was sampled.
    at: Instant,
}

impl Player {
    fn has_item(&self) -> bool {
        self.np.title.is_some() || self.np.url.is_some()
    }

    fn position_now(&self) -> i64 {
        let mut p = self.np.position_us;
        if self.np.status == Status::Playing {
            p += (self.at.elapsed().as_micros() as f64 * self.np.rate) as i64;
        }
        match self.np.length_us {
            Some(l) => p.clamp(0, l.max(0)),
            None => p.max(0),
        }
    }
}

#[interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn next(&self) {
        (self.sink)(Remote::Next);
    }

    fn previous(&self) {
        (self.sink)(Remote::Previous);
    }

    fn pause(&self) {
        (self.sink)(Remote::Pause);
    }

    fn play_pause(&self) {
        (self.sink)(Remote::Toggle);
    }

    fn stop(&self) {
        (self.sink)(Remote::Stop);
    }

    fn play(&self) {
        (self.sink)(Remote::Play);
    }

    fn seek(&self, offset: i64) {
        if self.np.can_seek {
            (self.sink)(Remote::SeekBy(offset));
        }
    }

    fn set_position(&self, track_id: ObjectPath<'_>, position: i64) {
        // Per the spec: ignore stale track ids and out-of-range positions.
        let in_range = position >= 0 && self.np.length_us.is_none_or(|l| position <= l);
        if self.np.can_seek && in_range && track_id.as_str() == track_path(self.np.track) {
            (self.sink)(Remote::SetPosition(position));
        }
    }

    fn open_uri(&self, uri: String) {
        (self.sink)(Remote::OpenUri(uri));
    }

    #[zbus(signal)]
    async fn seeked(emitter: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> &str {
        match self.np.status {
            Status::Playing => "Playing",
            Status::Paused => "Paused",
            Status::Stopped => "Stopped",
        }
    }

    #[zbus(property)]
    fn rate(&self) -> f64 {
        self.np.rate
    }

    #[zbus(property)]
    fn set_rate(&mut self, rate: f64) {
        // A rate of 0 means "pause" per the spec.
        if rate == 0.0 {
            (self.sink)(Remote::Pause);
        } else if rate.is_finite() {
            (self.sink)(Remote::Rate(rate.clamp(MIN_RATE, MAX_RATE)));
        }
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn minimum_rate(&self) -> f64 {
        MIN_RATE
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn maximum_rate(&self) -> f64 {
        MAX_RATE
    }

    #[zbus(property)]
    fn metadata(&self) -> HashMap<&str, Value<'_>> {
        let mut m = HashMap::new();
        if let Ok(path) = ObjectPath::try_from(track_path(self.np.track)) {
            m.insert("mpris:trackid", Value::new(path));
        }
        if let Some(l) = self.np.length_us {
            m.insert("mpris:length", Value::new(l));
        }
        if let Some(t) = &self.np.title {
            m.insert("xesam:title", Value::new(t.as_str()));
        }
        if let Some(a) = &self.np.artist {
            m.insert("xesam:artist", Value::new(vec![a.as_str()]));
        }
        if let Some(a) = &self.np.album {
            m.insert("xesam:album", Value::new(a.as_str()));
        }
        if let Some(u) = &self.np.url {
            m.insert("xesam:url", Value::new(u.as_str()));
        }
        m
    }

    #[zbus(property)]
    fn volume(&self) -> f64 {
        self.np.volume
    }

    #[zbus(property)]
    fn set_volume(&mut self, volume: f64) {
        if volume.is_finite() {
            (self.sink)(Remote::Volume(volume.max(0.0)));
        }
    }

    /// Clients poll this; it is extrapolated from the last sample, so it
    /// does not emit change signals (as the spec requires).
    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        self.position_now()
    }

    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.np.can_next
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.np.can_previous
    }

    #[zbus(property)]
    fn can_play(&self) -> bool {
        self.has_item()
    }

    #[zbus(property)]
    fn can_pause(&self) -> bool {
        self.has_item()
    }

    #[zbus(property)]
    fn can_seek(&self) -> bool {
        self.np.can_seek
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn can_control(&self) -> bool {
        true
    }
}

struct Update {
    np: NowPlaying,
    seeked: bool,
}

/// Handle to the MPRIS service thread. Dropping it closes the channel; the
/// thread then releases the bus name and exits.
pub struct Mpris {
    tx: SyncSender<Update>,
}

impl Mpris {
    pub fn spawn(sink: Sink) -> Option<Self> {
        let (tx, rx) = sync_channel(16);
        thread::Builder::new()
            .name("aether-mpris".into())
            .spawn(move || {
                if let Err(e) = serve(Arc::new(sink), &rx) {
                    tracing::warn!("media controls (MPRIS) unavailable: {e}");
                }
            })
            .map_err(|e| tracing::warn!("cannot start the MPRIS thread: {e}"))
            .ok()?;
        Some(Self { tx })
    }

    /// Queues a state update. Returns `false` if the queue is full (the
    /// caller retries later).
    pub fn update(&self, np: NowPlaying, seeked: bool) -> bool {
        !matches!(
            self.tx.try_send(Update { np, seeked }),
            Err(TrySendError::Full(_))
        )
    }
}

fn serve(sink: Arc<Sink>, rx: &Receiver<Update>) -> zbus::Result<()> {
    let build = |name: &str| {
        connection::Builder::session()?
            .method_timeout(CALL_TIMEOUT)
            .serve_at(
                PATH,
                Root {
                    sink: Arc::clone(&sink),
                },
            )?
            .serve_at(
                PATH,
                Player {
                    sink: Arc::clone(&sink),
                    np: NowPlaying::default(),
                    at: Instant::now(),
                },
            )?
            .name(name)?
            .build()
    };
    // The first instance takes the plain name; others add `.instance<pid>`,
    // as the specification recommends.
    let conn = match build(BUS_NAME) {
        Ok(c) => c,
        Err(_) => build(&format!("{BUS_NAME}.instance{}", std::process::id()))?,
    };
    let iface = conn.object_server().interface::<_, Player>(PATH)?;
    tracing::debug!("MPRIS service registered");
    while let Ok(Update { np, seeked }) = rx.recv() {
        let emitter = iface.signal_emitter();
        let mut p = iface.get_mut();
        let old = std::mem::replace(&mut p.np, np);
        p.at = Instant::now();
        let new = &p.np;
        let result: zbus::Result<()> = block_on(async {
            if old.status != new.status {
                p.playback_status_changed(emitter).await?;
            }
            if old.track != new.track
                || old.title != new.title
                || old.artist != new.artist
                || old.album != new.album
                || old.url != new.url
                || old.length_us != new.length_us
            {
                p.metadata_changed(emitter).await?;
            }
            if old.rate != new.rate {
                p.rate_changed(emitter).await?;
            }
            if old.volume != new.volume {
                p.volume_changed(emitter).await?;
            }
            if old.can_next != new.can_next {
                p.can_go_next_changed(emitter).await?;
            }
            if old.can_previous != new.can_previous {
                p.can_go_previous_changed(emitter).await?;
            }
            if old.can_seek != new.can_seek {
                p.can_seek_changed(emitter).await?;
            }
            if (old.title.is_some() || old.url.is_some()) != p.has_item() {
                p.can_play_changed(emitter).await?;
                p.can_pause_changed(emitter).await?;
            }
            if seeked {
                Player::seeked(emitter, p.position_now()).await?;
            }
            Ok(())
        });
        if let Err(e) = result {
            tracing::debug!("MPRIS signal failed: {e}");
        }
    }
    Ok(())
}

// -- Screensaver inhibition -------------------------------------------------

/// Handle to the inhibitor thread. Dropping it releases any inhibition.
pub struct Inhibitor {
    tx: SyncSender<bool>,
}

impl Inhibitor {
    pub fn spawn() -> Option<Self> {
        let (tx, rx) = sync_channel(4);
        thread::Builder::new()
            .name("aether-inhibit".into())
            .spawn(move || inhibit_loop(&rx))
            .map_err(|e| tracing::warn!("cannot start the inhibitor thread: {e}"))
            .ok()?;
        Some(Self { tx })
    }

    /// Returns `false` if the request could not be queued (retry later).
    pub fn set(&self, on: bool) -> bool {
        !matches!(self.tx.try_send(on), Err(TrySendError::Full(_)))
    }
}

const SS_NAME: &str = "org.freedesktop.ScreenSaver";
const SS_PATH: &str = "/org/freedesktop/ScreenSaver";

fn inhibit_loop(rx: &Receiver<bool>) {
    let conn =
        match connection::Builder::session().and_then(|b| b.method_timeout(CALL_TIMEOUT).build()) {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!("screensaver inhibition unavailable: {e}");
                return;
            }
        };
    let mut cookie: Option<u32> = None;
    let mut warned = false;
    let release = |cookie: &mut Option<u32>| {
        if let Some(c) = cookie.take()
            && let Err(e) =
                conn.call_method(Some(SS_NAME), SS_PATH, Some(SS_NAME), "UnInhibit", &(c,))
        {
            tracing::debug!("UnInhibit failed: {e}");
        }
    };
    while let Ok(on) = rx.recv() {
        if on && cookie.is_none() {
            let reply = conn
                .call_method(
                    Some(SS_NAME),
                    SS_PATH,
                    Some(SS_NAME),
                    "Inhibit",
                    &(APP_NAME, "Playing video"),
                )
                .and_then(|m| m.body().deserialize::<u32>());
            match reply {
                Ok(c) => {
                    tracing::debug!("screensaver inhibited (cookie {c})");
                    cookie = Some(c);
                }
                Err(e) if !warned => {
                    warned = true;
                    tracing::warn!("screensaver inhibition failed: {e}");
                }
                Err(_) => {}
            }
        } else if !on {
            release(&mut cookie);
        }
    }
    release(&mut cookie);
}
