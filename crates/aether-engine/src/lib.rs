//! The Aether playback engine.
//!
//! ```text
//!            commands                         events
//!   UI ───────────────▶ control thread ───────────────▶ UI
//!                           │ owns the session
//!            ┌──────────────┼───────────────────┐
//!            ▼              ▼                   ▼
//!     demux thread ──▶ video queue ──▶ video decode ──▶ frame queue ──▶ Presenter (UI thread)
//!      │  (subs)   └─▶ audio queue ──▶ audio decode ──▶ DSP ──▶ AudioOutput (device thread)
//!      ▼                                                             │
//!   SubtitleState ◀───────────── Presenter::subtitles ◀── master clock (audio)
//! ```
//!
//! All queues are bounded. Seeks use serial numbers so stale data is
//! discarded without global locks. See `docs/ARCHITECTURE.md`.

mod audio;
pub mod config;
mod control;
mod demux;
pub mod frame;
mod presenter;
mod queue;
mod session;
mod subs;
mod sync;
mod video;

pub use aether_audio::list_devices as audio_devices;
pub use aether_ffmpeg::{
    ImageFormat, LogLevel as FfmpegLogLevel, PixelLayout, Plane, license as ffmpeg_license,
    set_log_level as set_ffmpeg_log_level, versions as ffmpeg_versions,
};
pub use config::EngineConfig;
pub use frame::{Matrix, Transfer, VideoFrame};
pub use presenter::{FrameUpdate, Presenter};
pub use session::Waker;
pub use subs::SubtitleOverlay;

use aether_core::player::{Command, Event};
use aether_core::time::MediaTime;
use aether_ffmpeg::{
    Decoder, DecoderOptions, Frame, Input, Interrupt, MediaKind, OpenOptions, Receive,
    VideoConverter,
};
use control::{Control, Msg};
use crossbeam_channel::{Receiver, Sender, bounded};
use std::path::Path;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

/// Handle to the playback engine. Dropping it stops playback and joins
/// every engine thread.
pub struct Engine {
    tx: Sender<Msg>,
    events: Receiver<Event>,
    presenter: Arc<Presenter>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Engine")
    }
}

impl Engine {
    /// Starts the engine. `waker` is called (from engine threads) whenever
    /// events are queued or a new frame is ready; typically it requests a
    /// UI repaint.
    pub fn new(config: EngineConfig, waker: Waker) -> std::io::Result<Self> {
        let (tx, rx) = bounded(256);
        let (etx, erx) = bounded(1024);
        let presenter = Arc::new(Presenter::default());
        let control = Control::new(
            rx,
            session::EventSink::new(etx, waker),
            Arc::clone(&presenter),
            config,
        );
        let thread = std::thread::Builder::new()
            .name("aether-control".into())
            .spawn(move || control.run())?;
        Ok(Self {
            tx,
            events: erx,
            presenter,
            thread: Some(thread),
        })
    }

    /// Queues a command (never blocks; drops it if 256 are pending).
    pub fn send(&self, cmd: Command) {
        if self.tx.try_send(Msg::Cmd(cmd)).is_err() {
            tracing::warn!("engine command queue full; command dropped");
        }
    }

    /// Applies new configuration (subtitle style, DSP, device... take effect
    /// immediately; decoder options at the next open).
    pub fn set_config(&self, config: EngineConfig) {
        if self.tx.try_send(Msg::Config(Box::new(config))).is_err() {
            tracing::warn!("engine command queue full; configuration dropped");
        }
    }

    /// Next pending event, if any.
    pub fn poll_event(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }

    pub fn presenter(&self) -> &Arc<Presenter> {
        &self.presenter
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self
            .tx
            .send_timeout(Msg::Cmd(Command::Shutdown), Duration::from_secs(1));
        if let Some(t) = self.thread.take()
            && t.join().is_err()
        {
            tracing::error!("engine control thread panicked");
        }
    }
}

/// A small RGBA image (thumbnails).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    /// Straight RGBA8, tightly packed.
    pub data: Vec<u8>,
}

/// Decodes one picture near `at` and scales it to at most `max_width`
/// pixels wide (aspect preserved). Uses the cover art for audio files.
pub fn thumbnail(
    url: &str,
    at: MediaTime,
    max_width: u32,
    interrupt: Option<Interrupt>,
) -> Result<RgbaImage, String> {
    let opts = OpenOptions {
        interrupt,
        io_timeout: Some(Duration::from_secs(10)),
        ..Default::default()
    };
    let mut input = Input::open(url, &opts).map_err(|e| e.to_string())?;
    let streams = input.streams();
    let start_us = input.start_time_us().unwrap_or(0).max(0);
    let video = streams
        .iter()
        .find(|s| s.kind == MediaKind::Video && !s.disposition.attached_pic)
        .map(|s| s.index);
    let cover = streams
        .iter()
        .find(|s| s.disposition.attached_pic)
        .map(|s| s.index);
    let (stream, is_cover) = match (video, cover) {
        (Some(v), _) => (v, false),
        (None, Some(c)) => (c, true),
        (None, None) => return Err("no picture".into()),
    };
    let si = &streams[stream];
    let mut dec = Decoder::open(
        &input,
        stream,
        &DecoderOptions {
            threads: 2,
            ..Default::default()
        },
    )
    .map_err(|e| e.to_string())?;
    let mut frame = Frame::new().map_err(|e| e.to_string())?;
    let mut got = false;
    if is_cover {
        let pkt = input.attached_pic(stream).map_err(|e| e.to_string())?;
        dec.send(Some(&pkt)).map_err(|e| e.to_string())?;
        let _ = dec.send(None);
        got = dec.receive(&mut frame).map_err(|e| e.to_string())? == Receive::Frame;
    } else {
        if at > MediaTime::ZERO {
            let _ = input.seek(at.as_micros() + start_us, false);
        }
        for s in &streams {
            input.set_discard(s.index, s.index != stream);
        }
        let mut pkt = aether_ffmpeg::Packet::new().map_err(|e| e.to_string())?;
        let mut packets = 0;
        'outer: while packets < 2000 && input.read(&mut pkt).map_err(|e| e.to_string())? {
            if pkt.stream_index() != stream {
                continue;
            }
            packets += 1;
            let _ = dec.send(Some(&pkt));
            while dec.receive(&mut frame).map_err(|e| e.to_string())? == Receive::Frame {
                let pts = frame
                    .video_info()
                    .pts
                    .map_or(i64::MAX, |p| si.time_base.to_us(p) - start_us);
                // The first picture at/after the target; give up waiting for
                // it after a few hundred packets (sparse keyframes).
                if pts >= at.as_micros() - 50_000 || packets > 300 {
                    got = true;
                    break 'outer;
                }
            }
        }
        if !got {
            // Drain: short files may end before the decoder emits a picture.
            let _ = dec.send(None);
            got = dec.receive(&mut frame).map_err(|e| e.to_string())? == Receive::Frame;
        }
    }
    if !got {
        return Err("no frame decoded".into());
    }
    let info = frame.video_info();
    let sar = info
        .sample_aspect_ratio
        .or(si.sample_aspect_ratio)
        .filter(|r| r.num > 0 && r.den > 0)
        .map_or(1.0, |r| r.as_f64());
    let dw = (info.width as f64 * sar).max(1.0);
    let scale = (max_width.max(16) as f64 / dw).min(1.0);
    let w = ((dw * scale).round() as u32).max(2) & !1;
    let h = ((info.height as f64 * scale).round() as u32).max(2) & !1;
    let mut dst = Frame::new().map_err(|e| e.to_string())?;
    VideoConverter::default()
        .convert(&frame, PixelLayout::Rgba, w, h, &mut dst)
        .map_err(|e| e.to_string())?;
    let plane = dst
        .planes()
        .into_iter()
        .next()
        .ok_or("conversion produced no data")?;
    let mut data = Vec::with_capacity(w as usize * h as usize * 4);
    for row in 0..h as usize {
        data.extend_from_slice(
            &plane.data[row * plane.stride..row * plane.stride + w as usize * 4],
        );
    }
    Ok(RgbaImage {
        width: w,
        height: h,
        data,
    })
}

/// Saves `frame` as an image scaled to its display aspect ratio (the
/// container rotation is not applied).
pub fn save_screenshot(frame: &VideoFrame, path: &Path, format: ImageFormat) -> Result<(), String> {
    let w = ((frame.height as f64 * frame.display_aspect()).round() as u32).max(2);
    frame
        .frame
        .write_image(format, w, frame.height, path)
        .map_err(|e| e.to_string())
}
