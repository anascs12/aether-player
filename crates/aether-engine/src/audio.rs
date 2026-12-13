//! The audio decode thread: decode → resample to the device format →
//! tempo (pitch-preserving `atempo`, or `asetrate` when pitch correction is
//! off) → DSP (EQ, ReplayGain, balance, normaliser) → device ring buffer.
//!
//! The media time of everything written is tracked so the output can report
//! the audible time (the master clock). Without an output device the thread
//! paces itself against the system clock ("null sink") so playback timing
//! and end-of-media detection still work.

use crate::queue::{QItem, lock};
use crate::session::Shared;
use aether_audio::{AudioOutput, Dsp};
use aether_core::player::TrackId;
use aether_core::time::MediaTime;
use aether_ffmpeg::{
    AudioFilter, Decoder, DecoderOptions, Frame, Packet, Rational, Receive, Resampler, SendStatus,
};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// Format used when no output device exists.
const NULL_RATE: u32 = 48_000;
const NULL_CHANNELS: u16 = 2;
/// A jump in input timestamps larger than this is a discontinuity.
const DISCONTINUITY: MediaTime = MediaTime::from_millis(500);

/// FFmpeg filter description for playing at `speed`.
pub(crate) fn tempo_filter(speed: f64, rate: u32, pitch_correction: bool) -> Option<String> {
    if (speed - 1.0).abs() < 1e-3 {
        return None;
    }
    if !pitch_correction {
        let r = (rate as f64 * speed).round().max(1000.0) as u32;
        return Some(format!("asetrate={r},aresample={rate}"));
    }
    // atempo accepts 0.5–100 per instance; chain instances below 0.5.
    let mut parts = Vec::new();
    let mut s = speed;
    while s < 0.5 {
        parts.push("atempo=0.5".to_owned());
        s /= 0.5;
    }
    while s > 2.0 {
        parts.push("atempo=2.0".to_owned());
        s /= 2.0;
    }
    parts.push(format!("atempo={s:.6}"));
    Some(parts.join(","))
}

struct Chain {
    out: Option<Arc<AudioOutput>>,
    rate: u32,
    channels: u16,
    speed: f64,
    pitch: bool,
    resampler: Resampler,
    filter: Option<AudioFilter>,
    dsp: Dsp,
    dsp_gen: u64,
}

struct Source {
    id: TrackId,
    dec: Decoder,
    tb: Rational,
    start_us: i64,
}

struct AudioDecoder {
    sh: Arc<Shared>,
    src: Option<Source>,
    chain: Option<Chain>,
    frame: Frame,
    serial: u64,
    exact: Option<MediaTime>,
    /// Media time at the end of the last sample handed to the output.
    out_pos: Option<MediaTime>,
    /// Expected timestamp of the next input frame.
    in_next: Option<MediaTime>,
    pcm: Vec<f32>,
    filtered: Vec<f32>,
    errors: u64,
}

pub(crate) fn run(sh: Arc<Shared>) {
    let Ok(frame) = Frame::new() else {
        sh.audio_dead.store(true, Ordering::Release);
        return;
    };
    let mut a = AudioDecoder {
        sh: Arc::clone(&sh),
        src: None,
        chain: None,
        frame,
        serial: 0,
        exact: None,
        out_pos: None,
        in_next: None,
        pcm: Vec::new(),
        filtered: Vec::new(),
        errors: 0,
    };
    while !sh.aborted() {
        let Some(item) = sh.audio_q.pop(Duration::from_millis(20)) else {
            continue;
        };
        match item {
            QItem::Packet {
                pkt,
                serial,
                source,
            } => {
                if serial != sh.serial() {
                    continue;
                }
                a.sync_serial(serial);
                if a.src.as_ref().is_none_or(|s| s.id != source) && !a.open_source(source) {
                    continue;
                }
                a.decode(Some(&pkt));
            }
            QItem::Eof { serial } => {
                if serial != sh.serial() {
                    continue;
                }
                a.sync_serial(serial);
                if a.src.is_some() {
                    a.decode(None);
                    a.flush_tail();
                }
                sh.audio_eof_serial.store(serial, Ordering::Release);
            }
        }
    }
}

impl AudioDecoder {
    fn sync_serial(&mut self, serial: u64) {
        if serial != self.serial {
            self.serial = serial;
            if let Some(s) = self.src.as_mut() {
                s.dec.flush();
            }
            self.chain = None; // drops resampler/filter state
            self.exact = self.sh.exact_target(serial);
            self.out_pos = None;
            self.in_next = None;
        }
    }

    fn open_source(&mut self, id: TrackId) -> bool {
        let opened = match id {
            TrackId::Embedded(i) => self.sh.params.get(i).and_then(Option::as_ref).map(|p| {
                let st = &self.sh.streams[i];
                (
                    Decoder::open_params(p, &DecoderOptions::default()),
                    st.time_base,
                    self.sh.start_us,
                    st.codec_name.clone(),
                )
            }),
            TrackId::External(_) => lock(&self.sh.ext_audio)
                .iter()
                .find(|e| e.id == id)
                .map(|e| {
                    (
                        Decoder::open_params(&e.params, &DecoderOptions::default()),
                        e.info.time_base,
                        e.start_us,
                        e.info.codec_name.clone(),
                    )
                }),
        };
        match opened {
            Some((Ok(dec), tb, start_us, _)) => {
                self.src = Some(Source {
                    id,
                    dec,
                    tb,
                    start_us,
                });
                self.chain = None;
                self.out_pos = None;
                self.in_next = None;
                true
            }
            Some((Err(e), _, _, codec)) => {
                self.src = None;
                self.sh.audio_dead.store(true, Ordering::Release);
                self.sh
                    .warn(format!("No audio: cannot decode {codec} ({e})."));
                false
            }
            None => false,
        }
    }

    fn decode(&mut self, pkt: Option<&Packet>) {
        loop {
            let Some(src) = self.src.as_mut() else { return };
            match src.dec.send(pkt) {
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
                    self.note_error(&e);
                    return;
                }
            }
        }
    }

    fn note_error(&mut self, e: &aether_ffmpeg::Error) {
        self.errors += 1;
        if self.errors <= 5 || self.errors.is_multiple_of(100) {
            tracing::debug!("audio decode error #{}: {e}", self.errors);
        }
    }

    fn receive_all(&mut self) -> bool {
        loop {
            if self.sh.aborted() || self.serial != self.sh.serial() {
                return false;
            }
            let Some(src) = self.src.as_mut() else {
                return false;
            };
            match src.dec.receive(&mut self.frame) {
                Ok(Receive::Frame) => self.process(),
                Ok(Receive::Again) | Ok(Receive::Eof) => return true,
                Err(e) => {
                    self.note_error(&e);
                    return true;
                }
            }
        }
    }

    /// (Re)builds the conversion chain when the device, speed or pitch mode changed.
    fn ensure_chain(&mut self) -> bool {
        let out = self.sh.output();
        let (rate, channels) = out.as_ref().map_or((NULL_RATE, NULL_CHANNELS), |o| {
            let f = o.format();
            (f.sample_rate, f.channels)
        });
        let speed = self.sh.speed();
        let pitch = self.sh.pitch_correction.load(Ordering::Relaxed);
        let same_out = match (&self.chain, &out) {
            (Some(c), Some(o)) => c.out.as_ref().is_some_and(|co| Arc::ptr_eq(co, o)),
            (Some(c), None) => c.out.is_none(),
            (None, _) => false,
        };
        if let Some(c) = self.chain.as_mut() {
            if same_out && c.speed == speed && c.pitch == pitch {
                let cur_gen = self.sh.dsp_gen.load(Ordering::Acquire);
                if cur_gen != c.dsp_gen {
                    c.dsp_gen = cur_gen;
                    c.dsp.set_params(lock(&self.sh.dsp).clone());
                }
                return true;
            }
            if same_out {
                // Only the tempo changed: rebuild the filter, keep the rest.
                c.speed = speed;
                c.pitch = pitch;
                c.filter = tempo_filter(speed, rate, pitch)
                    .and_then(|d| AudioFilter::new(rate, channels, &d).ok());
                return true;
            }
        }
        let resampler = match Resampler::new(rate, channels) {
            Ok(r) => r,
            Err(e) => {
                tracing::error!("resampler: {e}");
                return false;
            }
        };
        let filter = tempo_filter(speed, rate, pitch).and_then(|d| {
            match AudioFilter::new(rate, channels, &d) {
                Ok(f) => Some(f),
                Err(e) => {
                    tracing::warn!("tempo filter {d:?} failed: {e}");
                    None
                }
            }
        });
        let dsp_gen = self.sh.dsp_gen.load(Ordering::Acquire);
        let dsp = Dsp::new(rate, channels as usize, lock(&self.sh.dsp).clone());
        self.chain = Some(Chain {
            out,
            rate,
            channels,
            speed,
            pitch,
            resampler,
            filter,
            dsp,
            dsp_gen,
        });
        true
    }

    fn process(&mut self) {
        let info = self.frame.audio_info();
        let Some(src) = self.src.as_ref() else { return };
        let mut pts = match info.pts {
            Some(p) => MediaTime::from_micros(src.tb.to_us(p) - src.start_us),
            None => self.in_next.unwrap_or(MediaTime::ZERO),
        };
        let dur = MediaTime::from_secs_f64(info.nb_samples as f64 / info.sample_rate.max(1) as f64);
        let discontinuity = self
            .in_next
            .is_some_and(|n| (pts - n).abs() > DISCONTINUITY);
        self.in_next = Some(pts + dur);
        if let Some(t) = self.exact
            && pts + dur <= t
        {
            return;
        }
        if !self.ensure_chain() {
            return;
        }
        let Some(c) = self.chain.as_mut() else { return };
        self.pcm.clear();
        if let Err(e) = c.resampler.convert(Some(&self.frame), &mut self.pcm) {
            tracing::debug!("resample failed: {e}");
            return;
        }
        let ch = c.channels as usize;
        if let Some(t) = self.exact.take()
            && pts < t
        {
            let skip = ((t - pts).as_secs_f64() * c.rate as f64) as usize * ch;
            self.pcm.drain(..skip.min(self.pcm.len()));
            pts = t;
        }
        if self.out_pos.is_none() || (discontinuity && c.filter.is_none()) {
            self.out_pos = Some(pts);
        }
        let mut buf = std::mem::take(&mut self.pcm);
        if let Some(f) = c.filter.as_mut() {
            self.filtered.clear();
            if f.push(&buf).is_ok() {
                let _ = f.pull(&mut self.filtered);
            }
            std::mem::swap(&mut buf, &mut self.filtered);
        }
        c.dsp.process(&mut buf);
        self.write(&buf);
        self.pcm = buf;
        if let Some(p) = self.out_pos {
            self.sh
                .last_audio_end_us
                .fetch_max(p.as_micros(), Ordering::AcqRel);
        }
    }

    /// Pushes resampler/filter tails at end of stream.
    fn flush_tail(&mut self) {
        let Some(c) = self.chain.as_mut() else { return };
        let mut buf = Vec::new();
        let _ = c.resampler.convert(None, &mut buf);
        if let Some(f) = c.filter.as_mut() {
            let mut out = Vec::new();
            if !buf.is_empty() {
                let _ = f.push(&buf);
            }
            let _ = f.push(&[]);
            let _ = f.pull(&mut out);
            buf = out;
        }
        c.dsp.process(&mut buf);
        if !buf.is_empty() {
            self.write(&buf);
        }
        if let Some(p) = self.out_pos {
            self.sh
                .last_audio_end_us
                .fetch_max(p.as_micros(), Ordering::AcqRel);
        }
    }

    /// Writes `samples` to the device, waiting for room; gives up on seek/abort.
    fn write(&mut self, samples: &[f32]) {
        let Some(c) = self.chain.as_ref() else { return };
        let (rate, ch, speed) = (c.rate as f64, c.channels as usize, c.speed);
        let Some(mut pos) = self.out_pos else { return };
        let mut off = 0;
        while off < samples.len() {
            if self.sh.aborted() || self.serial != self.sh.serial() {
                return;
            }
            let remaining = (samples.len() - off) / ch;
            let span = MediaTime::from_secs_f64(remaining as f64 / rate * speed);
            match &c.out {
                Some(out) => {
                    let n = {
                        let _g = lock(&self.sh.audio_gate);
                        if self.serial != self.sh.serial() {
                            return;
                        }
                        out.write(&samples[off..], pos + span, speed)
                    };
                    if n == 0 {
                        if out.has_failed() {
                            return; // the control thread reopens the device
                        }
                        std::thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    off += n * ch;
                    pos += MediaTime::from_secs_f64(n as f64 / rate * speed);
                    self.out_pos = Some(pos);
                }
                None => {
                    // Null sink: wait until the clock is close, then discard.
                    let ahead = {
                        let mut clk = lock(&self.sh.clock);
                        pos - clk.get(None, Instant::now())
                    };
                    if ahead > MediaTime::from_millis(200) {
                        std::thread::sleep(Duration::from_millis(10));
                        continue;
                    }
                    off = samples.len();
                    pos += span;
                    self.out_pos = Some(pos);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tempo_filter_descriptions() {
        assert_eq!(tempo_filter(1.0, 48000, true), None);
        assert_eq!(tempo_filter(1.5, 48000, true).unwrap(), "atempo=1.500000");
        assert_eq!(
            tempo_filter(4.0, 48000, true).unwrap(),
            "atempo=2.0,atempo=2.000000"
        );
        assert_eq!(
            tempo_filter(0.25, 48000, true).unwrap(),
            "atempo=0.5,atempo=0.500000"
        );
        assert_eq!(
            tempo_filter(2.0, 48000, false).unwrap(),
            "asetrate=96000,aresample=48000"
        );
    }

    #[test]
    fn tempo_filters_build_in_ffmpeg() {
        for speed in [0.25, 0.5, 0.75, 1.25, 2.0, 4.0] {
            for pitch in [true, false] {
                let d = tempo_filter(speed, 48000, pitch).unwrap();
                let mut f = AudioFilter::new(48000, 2, &d).unwrap_or_else(|e| panic!("{d}: {e}"));
                let input = vec![0.1f32; 48000 * 2];
                f.push(&input).unwrap();
                f.push(&[]).unwrap();
                let mut out = Vec::new();
                f.pull(&mut out).unwrap();
                let got = out.len() as f64 / 2.0 / 48000.0;
                let want = 1.0 / speed;
                assert!(
                    (got - want).abs() < 0.1 * want + 0.05,
                    "{d}: {got}s for {want}s"
                );
            }
        }
    }
}
