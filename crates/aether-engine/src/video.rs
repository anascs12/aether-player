//! The video decode thread.

use crate::frame::VideoFrame;
use crate::queue::{QItem, lock};
use crate::session::{Shared, normalize_frame};
use aether_core::player::{Deinterlace, Event};
use aether_core::time::MediaTime;
use aether_ffmpeg::{
    Decoder, DecoderOptions, Frame, Packet, Receive, SendStatus, VideoConverter, VideoFilter,
};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// Hardware decode errors tolerated before falling back to software.
const HW_ERROR_LIMIT: u32 = 3;

struct VideoDecoder {
    sh: Arc<Shared>,
    stream: usize,
    dec: Decoder,
    hw: bool,
    hw_errors: u32,
    frame: Frame,
    conv: VideoConverter,
    filter: Option<VideoFilter>,
    filter_out: Frame,
    deint_gen: u64,
    serial: u64,
    exact: Option<MediaTime>,
    next_pts: Option<MediaTime>,
    default_dur: MediaTime,
    reported_hw: bool,
    decode_errors: u64,
}

/// Takes the decoded frame out of `slot`, leaving a fresh one (None on OOM).
fn swap_frame(slot: &mut Frame) -> Option<Frame> {
    Frame::new().ok().map(|f| std::mem::replace(slot, f))
}

fn open_decoder(sh: &Shared, stream: usize, hw: bool) -> Result<Decoder, String> {
    let params = sh
        .params
        .get(stream)
        .and_then(Option::as_ref)
        .ok_or("missing codec parameters")?;
    let opts = DecoderOptions {
        threads: sh.decoder_threads,
        hwaccel: hw,
        ..Default::default()
    };
    Decoder::open_params(params, &opts).map_err(|e| e.to_string())
}

pub(crate) fn run(sh: Arc<Shared>, stream: usize) {
    let st = &sh.streams[stream];
    let dec = match open_decoder(&sh, stream, sh.hwaccel).or_else(|e| {
        if sh.hwaccel {
            tracing::warn!("hardware-enabled decoder failed to open ({e}); trying software");
            open_decoder(&sh, stream, false)
        } else {
            Err(e)
        }
    }) {
        Ok(d) => d,
        Err(e) => {
            sh.video_dead.store(true, Ordering::Release);
            sh.warn(format!("No video: cannot decode {} ({e}).", st.codec_name));
            return;
        }
    };
    let default_dur = st
        .frame_rate
        .filter(|r| r.is_valid() && r.as_f64() > 0.5)
        .map_or(MediaTime::from_millis(40), |r| {
            MediaTime::from_secs_f64(1.0 / r.as_f64())
        });
    let (Ok(frame), Ok(filter_out)) = (Frame::new(), Frame::new()) else {
        sh.video_dead.store(true, Ordering::Release);
        return;
    };
    let mut v = VideoDecoder {
        hw: sh.hwaccel,
        sh: Arc::clone(&sh),
        stream,
        dec,
        hw_errors: 0,
        frame,
        conv: VideoConverter::default(),
        filter: None,
        filter_out,
        deint_gen: 0,
        serial: 0,
        exact: None,
        next_pts: None,
        default_dur,
        reported_hw: false,
        decode_errors: 0,
    };
    while !sh.aborted() {
        let Some(item) = sh.video_q.pop(Duration::from_millis(20)) else {
            continue;
        };
        match item {
            QItem::Packet { pkt, serial, .. } => {
                if serial != sh.serial() {
                    continue;
                }
                v.sync_serial(serial);
                v.decode(Some(&pkt));
            }
            QItem::Eof { serial } => {
                if serial != sh.serial() {
                    continue;
                }
                v.sync_serial(serial);
                v.decode(None);
                v.drain_filter(true);
                sh.video_eof_serial.store(serial, Ordering::Release);
            }
        }
    }
}

impl VideoDecoder {
    fn sync_serial(&mut self, serial: u64) {
        if serial != self.serial {
            self.dec.flush();
            self.filter = None;
            self.serial = serial;
            self.exact = self.sh.exact_target(serial);
            self.next_pts = None;
        }
    }

    fn decode(&mut self, pkt: Option<&Packet>) {
        loop {
            match self.dec.send(pkt) {
                Ok(SendStatus::Accepted) => {
                    self.receive_all();
                    return;
                }
                Ok(SendStatus::Full) => {
                    if !self.receive_all() {
                        return;
                    }
                }
                Err(e) => {
                    self.on_error(&e);
                    return;
                }
            }
        }
    }

    /// Receives every available frame; false if decoding must stop for this packet.
    fn receive_all(&mut self) -> bool {
        loop {
            if self.sh.aborted() || self.serial != self.sh.serial() {
                return false;
            }
            match self.dec.receive(&mut self.frame) {
                Ok(Receive::Frame) => {
                    self.sh
                        .counters
                        .frames_decoded
                        .fetch_add(1, Ordering::Relaxed);
                    if !self.reported_hw {
                        self.reported_hw = true;
                        *lock(&self.sh.hw_decoder) = Some(self.dec.hw_name());
                    }
                    let Some(f) = swap_frame(&mut self.frame) else {
                        return false;
                    };
                    self.process(f);
                }
                Ok(Receive::Again) | Ok(Receive::Eof) => return true,
                Err(e) => {
                    self.on_error(&e);
                    return true;
                }
            }
        }
    }

    fn on_error(&mut self, e: &aether_ffmpeg::Error) {
        self.decode_errors += 1;
        if self.decode_errors <= 5 || self.decode_errors.is_multiple_of(100) {
            tracing::debug!("video decode error #{}: {e}", self.decode_errors);
        }
        if self.hw && self.dec.hw_name().is_some() {
            self.hw_errors += 1;
            if self.hw_errors >= HW_ERROR_LIMIT {
                match open_decoder(&self.sh, self.stream, false) {
                    Ok(d) => {
                        self.dec = d;
                        self.hw = false;
                        self.reported_hw = false;
                        self.sh
                            .warn("Hardware decoding failed; switched to software decoding.");
                    }
                    Err(err) => tracing::error!("software fallback failed: {err}"),
                }
            }
        }
    }

    fn process(&mut self, frame: Frame) {
        let info = frame.video_info();
        let tb = self.sh.streams[self.stream].time_base;
        let pts = match info.pts {
            Some(p) => MediaTime::from_micros(tb.to_us(p) - self.sh.start_us),
            None => self.next_pts.unwrap_or(MediaTime::ZERO),
        };
        let dur = if info.duration > 0 {
            MediaTime::from_micros(tb.to_us(info.duration))
        } else {
            self.default_dur
        };
        self.next_pts = Some(pts + dur);
        if let Some(t) = self.exact {
            if pts + dur <= t {
                return; // before the exact-seek target
            }
            self.exact = None;
        }

        let cur_gen = self.sh.deint_gen.load(Ordering::Acquire);
        if cur_gen != self.deint_gen {
            self.deint_gen = cur_gen;
            self.filter = None;
        }
        let mode = *lock(&self.sh.deinterlace);
        let want = match mode {
            Deinterlace::Off => false,
            Deinterlace::On => true,
            Deinterlace::Auto => info.interlaced || self.filter.is_some(),
        };
        if !want {
            self.emit(frame, pts, dur);
            return;
        }
        if self.filter.is_none() {
            // bwdif (as in mpv's default) keeps the frame rate; with
            // deint=interlaced it passes progressive frames through.
            let deint = if mode == Deinterlace::On {
                "all"
            } else {
                "interlaced"
            };
            match VideoFilter::new(
                &frame,
                tb,
                &format!("bwdif=mode=send_frame:parity=auto:deint={deint}"),
            ) {
                Ok(f) => self.filter = Some(f),
                Err(e) => {
                    tracing::warn!("deinterlacer unavailable: {e}");
                    *lock(&self.sh.deinterlace) = Deinterlace::Off;
                    self.emit(frame, pts, dur);
                    return;
                }
            }
        }
        let mut frame = frame;
        if let Some(f) = self.filter.as_mut()
            && let Err(e) = f.push(Some(&mut frame))
        {
            tracing::warn!("deinterlace push failed: {e}");
            self.filter = None;
            return;
        }
        self.drain_filter(false);
    }

    fn drain_filter(&mut self, eof: bool) {
        let tb = self.sh.streams[self.stream].time_base;
        if eof && let Some(f) = self.filter.as_mut() {
            let _ = f.push(None);
        }
        loop {
            let Some(f) = self.filter.as_mut() else {
                return;
            };
            match f.pull(&mut self.filter_out) {
                Ok(true) => {
                    let Some(out) = swap_frame(&mut self.filter_out) else {
                        return;
                    };
                    let i = out.video_info();
                    let pts = i.pts.map_or(self.next_pts.unwrap_or(MediaTime::ZERO), |p| {
                        MediaTime::from_micros(tb.to_us(p) - self.sh.start_us)
                    });
                    let dur = if i.duration > 0 {
                        MediaTime::from_micros(tb.to_us(i.duration))
                    } else {
                        self.default_dur
                    };
                    self.emit(out, pts, dur);
                }
                Ok(false) => return,
                Err(e) => {
                    tracing::debug!("deinterlace pull failed: {e}");
                    return;
                }
            }
        }
    }

    fn emit(&mut self, frame: Frame, pts: MediaTime, dur: MediaTime) {
        let (frame, info) = match normalize_frame(frame, &mut self.conv) {
            Ok(x) => x,
            Err(e) => {
                tracing::debug!("pixel conversion failed: {e}");
                return;
            }
        };
        let vf = Arc::new(VideoFrame {
            frame,
            layout: info.layout,
            width: info.width,
            height: info.height,
            color: info.color,
            sample_aspect_ratio: info
                .sample_aspect_ratio
                .or(self.sh.streams[self.stream].sample_aspect_ratio),
            pts,
            duration: dur,
            rotation: self.sh.streams[self.stream].rotation_deg,
            id: self.sh.frame_ids.fetch_add(1, Ordering::Relaxed),
            serial: self.serial,
        });
        let sh = &self.sh;
        if sh.frames.push(vf, &sh.serial, || sh.aborted()) {
            sh.last_video_end_us
                .fetch_max((pts + dur).as_micros(), Ordering::AcqRel);
            sh.events.wake();
        }
    }
}

/// Used by the control thread to report the decoder once known.
pub(crate) fn take_hw_report(sh: &Shared) -> Option<Event> {
    lock(&sh.hw_decoder).take().map(Event::HardwareDecoding)
}
