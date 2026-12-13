//! Audio output through cpal (CoreAudio / WASAPI / ALSA-PipeWire-Pulse) and
//! the audio master clock.
//!
//! The cpal stream lives on a dedicated owner thread because `cpal::Stream`
//! is not `Send` on every platform. Producers call [`AudioOutput::write`]
//! (non-blocking) with device-format interleaved `f32` and the media time at
//! the end of the written block; the device callback pops from a lock-free
//! ring and records, under a seqlock of atomics, which frames it handed to the
//! device and when they will be heard. [`AudioOutput::clock`] turns that into
//! the media time currently audible.

use crate::ring::SampleRing;
use aether_core::time::MediaTime;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    #[error("no audio output device is available")]
    NoDevice,
    #[error("audio device error: {0}")]
    Device(String),
    #[error("unsupported audio sample format {0:?}")]
    UnsupportedFormat(SampleFormat),
    #[error("audio thread failed to start")]
    Thread,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputFormat {
    pub sample_rate: u32,
    pub channels: u16,
}

/// Names of the available output devices (for the settings UI).
pub fn list_devices() -> Vec<String> {
    let host = cpal::default_host();
    match host.output_devices() {
        Ok(devs) => devs
            .filter_map(|d| d.description().ok().map(|desc| desc.name().to_owned()))
            .collect(),
        Err(e) => {
            tracing::warn!("cannot enumerate audio devices: {e}");
            Vec::new()
        }
    }
}

/// Timing of the most recent device callback, published with a seqlock.
#[derive(Debug, Default)]
struct CallbackTiming {
    seq: AtomicU64,
    /// Frame counter of the first frame handed out in the last callback.
    start: AtomicU64,
    /// Frames handed out (excluding silence padding).
    frames: AtomicU64,
    /// When the first handed-out frame will be audible, ns since `base`.
    play_at_ns: AtomicU64,
}

#[derive(Debug, Clone, Copy)]
struct TimingSnapshot {
    start: u64,
    frames: u64,
    play_at_ns: u64,
}

impl CallbackTiming {
    fn publish(&self, start: u64, frames: u64, play_at_ns: u64) {
        self.seq.fetch_add(1, Ordering::AcqRel); // odd: writing
        self.start.store(start, Ordering::Relaxed);
        self.frames.store(frames, Ordering::Relaxed);
        self.play_at_ns.store(play_at_ns, Ordering::Relaxed);
        self.seq.fetch_add(1, Ordering::AcqRel); // even: stable
    }

    fn read(&self) -> Option<TimingSnapshot> {
        for _ in 0..64 {
            let s1 = self.seq.load(Ordering::Acquire);
            if s1 % 2 == 1 {
                std::hint::spin_loop();
                continue;
            }
            let snap = TimingSnapshot {
                start: self.start.load(Ordering::Relaxed),
                frames: self.frames.load(Ordering::Relaxed),
                play_at_ns: self.play_at_ns.load(Ordering::Relaxed),
            };
            if self.seq.load(Ordering::Acquire) == s1 {
                return (s1 > 0).then_some(snap);
            }
        }
        None
    }
}

/// Producer-side mapping from ring frame counters to media time.
#[derive(Debug, Clone, Copy)]
struct PtsMark {
    /// Ring frame counter at the end of the last write.
    frame: u64,
    /// Media time at that frame.
    pts: MediaTime,
    /// Media time per real second for the written audio.
    speed: f64,
}

#[derive(Debug)]
struct Shared {
    ring: SampleRing,
    rate: u32,
    base: Instant,
    timing: CallbackTiming,
    mark: Mutex<Option<PtsMark>>,
    paused: AtomicBool,
    volume_bits: AtomicU32,
    muted: AtomicBool,
    /// Count underruns only while the engine expects continuous audio.
    expect_data: AtomicBool,
    underruns: AtomicU64,
    failed: AtomicBool,
}

impl Shared {
    fn target_gain(&self) -> f32 {
        if self.muted.load(Ordering::Relaxed) {
            0.0
        } else {
            f32::from_bits(self.volume_bits.load(Ordering::Relaxed))
        }
    }
}

/// Callback-side state (owned by the device thread).
struct CallbackState {
    shared: Arc<Shared>,
    scratch: Vec<f32>,
    gain: f32,
}

impl CallbackState {
    fn fill<T: SizedSample + FromSample<f32>>(
        &mut self,
        out: &mut [T],
        info: &cpal::OutputCallbackInfo,
    ) {
        let sh = &self.shared;
        let ch = sh.ring.channels();
        let frames_wanted = out.len() / ch;
        if self.scratch.len() < out.len() {
            self.scratch.resize(out.len(), 0.0);
        }
        let mut start = 0;
        let got = if sh.paused.load(Ordering::Relaxed) {
            0
        } else {
            sh.ring
                .pop(&mut self.scratch[..frames_wanted * ch], &mut start)
        };
        if got < frames_wanted
            && !sh.paused.load(Ordering::Relaxed)
            && sh.expect_data.load(Ordering::Relaxed)
        {
            sh.underruns.fetch_add(1, Ordering::Relaxed);
        }
        if got > 0 {
            let ts = info.timestamp();
            let latency = ts
                .playback
                .checked_duration_since(ts.callback)
                .unwrap_or(Duration::ZERO);
            let play_at = Instant::now() + latency;
            let ns = play_at.saturating_duration_since(sh.base).as_nanos() as u64;
            sh.timing.publish(start, got as u64, ns);
        }
        // Volume ramp over this buffer avoids zipper noise on changes.
        let target = sh.target_gain();
        let n = got * ch;
        let step = if n > 0 {
            (target - self.gain) / n as f32
        } else {
            0.0
        };
        for (i, o) in out.iter_mut().enumerate() {
            let s = if i < n {
                self.gain += step;
                (self.scratch[i] * self.gain).clamp(-1.0, 1.0)
            } else {
                0.0
            };
            *o = T::from_sample(s);
        }
        self.gain = target;
    }
}

/// An open audio output device.
pub struct AudioOutput {
    shared: Arc<Shared>,
    format: OutputFormat,
    device_name: String,
    stop_tx: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for AudioOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioOutput")
            .field("format", &self.format)
            .field("device", &self.device_name)
            .finish()
    }
}

/// Target amount of audio buffered ahead of the device.
pub const TARGET_BUFFER: Duration = Duration::from_millis(200);

fn pick_device(host: &cpal::Host, name: Option<&str>) -> Option<cpal::Device> {
    if let Some(want) = name
        && let Ok(mut devs) = host.output_devices()
        && let Some(d) = devs.find(|d| d.description().is_ok_and(|desc| desc.name() == want))
    {
        return Some(d);
    }
    if name.is_some() {
        tracing::warn!("audio device {name:?} not found; using the default device");
    }
    host.default_output_device()
}

/// Errors after which the stream keeps playing: an underrun (cpal re-prepares
/// the device), a followed route change, or a refused realtime priority.
fn stream_survives(kind: cpal::ErrorKind) -> bool {
    matches!(
        kind,
        cpal::ErrorKind::Xrun | cpal::ErrorKind::DeviceChanged | cpal::ErrorKind::RealtimeDenied
    )
}

fn build_stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    shared: Arc<Shared>,
) -> Result<cpal::Stream, AudioError> {
    let err_shared = Arc::clone(&shared);
    let mut state = CallbackState {
        gain: shared.target_gain(),
        shared,
        scratch: Vec::new(),
    };
    device
        .build_output_stream(
            *config,
            move |out: &mut [T], info: &cpal::OutputCallbackInfo| state.fill(out, info),
            move |e: cpal::Error| {
                if stream_survives(e.kind()) {
                    // cpal recovers from these itself; reopening the device
                    // (and re-seeking) would turn a short glitch into a jump.
                    tracing::debug!("audio stream: {e}");
                } else {
                    tracing::error!("audio stream error: {e}");
                    err_shared.failed.store(true, Ordering::Relaxed);
                }
            },
            Some(Duration::from_secs(5)),
        )
        .map_err(|e| AudioError::Device(e.to_string()))
}

impl AudioOutput {
    /// Opens `device` (or the system default) at its preferred format.
    pub fn open(device: Option<&str>, volume: f32, muted: bool) -> Result<Self, AudioError> {
        let (ready_tx, ready_rx) =
            mpsc::channel::<Result<(Arc<Shared>, OutputFormat, String), AudioError>>();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let want = device.map(str::to_owned);
        let thread = std::thread::Builder::new()
            .name("aether-audio-out".into())
            .spawn(move || {
                let host = cpal::default_host();
                let setup = (|| {
                    let dev = pick_device(&host, want.as_deref()).ok_or(AudioError::NoDevice)?;
                    let name = dev
                        .description()
                        .map(|d| d.name().to_owned())
                        .unwrap_or_else(|_| "Unknown".into());
                    let cfg = dev
                        .default_output_config()
                        .map_err(|e| AudioError::Device(e.to_string()))?;
                    let format = OutputFormat {
                        sample_rate: cfg.sample_rate(),
                        channels: cfg.channels().max(1),
                    };
                    let ring_frames = (format.sample_rate as usize).max(8000); // ~1 s of headroom
                    let shared = Arc::new(Shared {
                        ring: SampleRing::new(ring_frames, format.channels as usize),
                        rate: format.sample_rate,
                        base: Instant::now(),
                        timing: CallbackTiming::default(),
                        mark: Mutex::new(None),
                        paused: AtomicBool::new(true),
                        volume_bits: AtomicU32::new(volume.clamp(0.0, 1.5).to_bits()),
                        muted: AtomicBool::new(muted),
                        expect_data: AtomicBool::new(false),
                        underruns: AtomicU64::new(0),
                        failed: AtomicBool::new(false),
                    });
                    let config: cpal::StreamConfig = cfg.config();
                    let sh = Arc::clone(&shared);
                    let stream = match cfg.sample_format() {
                        SampleFormat::F32 => build_stream::<f32>(&dev, &config, sh)?,
                        SampleFormat::I16 => build_stream::<i16>(&dev, &config, sh)?,
                        SampleFormat::U16 => build_stream::<u16>(&dev, &config, sh)?,
                        SampleFormat::I32 => build_stream::<i32>(&dev, &config, sh)?,
                        SampleFormat::F64 => build_stream::<f64>(&dev, &config, sh)?,
                        SampleFormat::U8 => build_stream::<u8>(&dev, &config, sh)?,
                        other => return Err(AudioError::UnsupportedFormat(other)),
                    };
                    stream
                        .play()
                        .map_err(|e| AudioError::Device(e.to_string()))?;
                    Ok((stream, shared, format, name))
                })();
                match setup {
                    Ok((stream, shared, format, name)) => {
                        tracing::info!(
                            "audio output: {name} ({} Hz, {} ch)",
                            format.sample_rate,
                            format.channels
                        );
                        let _ = ready_tx.send(Ok((shared, format, name)));
                        // Keep the stream alive until asked to stop.
                        let _ = stop_rx.recv();
                        drop(stream);
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                    }
                }
            })
            .map_err(|_| AudioError::Thread)?;
        match ready_rx.recv() {
            Ok(Ok((shared, format, device_name))) => Ok(Self {
                shared,
                format,
                device_name,
                stop_tx: Some(stop_tx),
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                let _ = thread.join();
                Err(AudioError::Thread)
            }
        }
    }

    pub fn format(&self) -> OutputFormat {
        self.format
    }
    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    /// Writes as many frames as fit without blocking; returns frames written.
    /// `end_pts` is the media time just after the *whole* `samples` block;
    /// when only part fits, the mark is adjusted proportionally.
    pub fn write(&self, samples: &[f32], end_pts: MediaTime, speed: f64) -> usize {
        let ch = self.format.channels as usize;
        let total = samples.len() / ch;
        let n = self.shared.ring.push(samples);
        if n > 0 {
            let missing = (total - n) as f64 / self.format.sample_rate as f64 * speed;
            let pts = end_pts - MediaTime::from_secs_f64(missing);
            let frame = self.shared.ring.written();
            if let Ok(mut m) = self.shared.mark.lock() {
                *m = Some(PtsMark { frame, pts, speed });
            }
        }
        n
    }

    pub fn free_frames(&self) -> usize {
        self.shared.ring.free_frames()
    }

    pub fn buffered(&self) -> Duration {
        Duration::from_secs_f64(
            self.shared.ring.buffered_frames() as f64 / self.format.sample_rate as f64,
        )
    }

    /// Discards buffered audio and forgets the clock (after a seek).
    pub fn flush(&self) {
        self.shared.ring.flush();
        if let Ok(mut m) = self.shared.mark.lock() {
            *m = None;
        }
        self.shared.timing.publish(0, 0, 0);
    }

    pub fn set_paused(&self, paused: bool) {
        self.shared.paused.store(paused, Ordering::Relaxed);
    }
    pub fn set_volume(&self, v: f32) {
        let v = if v.is_finite() {
            v.clamp(0.0, 1.5)
        } else {
            1.0
        };
        self.shared
            .volume_bits
            .store(v.to_bits(), Ordering::Relaxed);
    }
    pub fn set_muted(&self, m: bool) {
        self.shared.muted.store(m, Ordering::Relaxed);
    }
    pub fn set_expect_data(&self, e: bool) {
        self.shared.expect_data.store(e, Ordering::Relaxed);
    }
    pub fn underruns(&self) -> u64 {
        self.shared.underruns.load(Ordering::Relaxed)
    }
    /// The device reported an error (e.g. it was unplugged); reopen output.
    pub fn has_failed(&self) -> bool {
        self.shared.failed.load(Ordering::Relaxed)
    }

    /// Media time currently audible, or `None` before any audio was played
    /// since the last flush.
    pub fn clock(&self, now: Instant) -> Option<MediaTime> {
        let mark = (*self.shared.mark.lock().ok()?)?;
        let t = self.shared.timing.read()?;
        if t.frames == 0 && t.play_at_ns == 0 {
            return None;
        }
        // A callback that popped audio just before a flush can publish its
        // timing just after it; that audio is gone, so it says nothing about
        // the new position.
        if t.start < self.shared.ring.flushed_at() {
            return None;
        }
        let rate = self.shared.rate as f64;
        // Media time of the first frame handed out in the last callback.
        let behind = mark.frame.saturating_sub(t.start) as f64 / rate * mark.speed;
        let media_at_start = mark.pts - MediaTime::from_secs_f64(behind);
        if self.shared.paused.load(Ordering::Relaxed) {
            // Frames of the last callback were heard; next unplayed is start+frames.
            return Some(
                media_at_start + MediaTime::from_secs_f64(t.frames as f64 / rate * mark.speed),
            );
        }
        let now_ns = now.saturating_duration_since(self.shared.base).as_nanos() as u64;
        let since = now_ns.saturating_sub(t.play_at_ns) as f64 / 1e9;
        // Don't extrapolate past what was handed out (+ a small margin) if callbacks stall.
        let max = t.frames as f64 / rate + 0.05;
        Some(media_at_start + MediaTime::from_secs_f64(since.min(max) * mark.speed))
    }
}

impl Drop for AudioOutput {
    fn drop(&mut self) {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn underruns_do_not_count_as_a_dead_device() {
        assert!(stream_survives(cpal::ErrorKind::Xrun));
        assert!(stream_survives(cpal::ErrorKind::DeviceChanged));
        assert!(!stream_survives(cpal::ErrorKind::DeviceNotAvailable));
        assert!(!stream_survives(cpal::ErrorKind::StreamInvalidated));
        assert!(!stream_survives(cpal::ErrorKind::BackendError));
    }

    #[test]
    fn seqlock_round_trip() {
        let t = CallbackTiming::default();
        assert!(t.read().is_none(), "nothing published yet");
        t.publish(10, 20, 30);
        let s = t.read().unwrap();
        assert_eq!((s.start, s.frames, s.play_at_ns), (10, 20, 30));
    }

    /// Opens the real default device when one exists. Skips silently on CI
    /// machines without audio hardware.
    #[test]
    fn opens_default_device_if_present() {
        match AudioOutput::open(None, 0.0, true) {
            Ok(out) => {
                let f = out.format();
                assert!(f.sample_rate >= 8000 && f.channels >= 1);
                let silence = vec![0.0f32; f.channels as usize * 4800];
                out.set_paused(false);
                let n = out.write(&silence, MediaTime::from_millis(100), 1.0);
                assert!(n > 0);
                std::thread::sleep(Duration::from_millis(300));
                let c = out.clock(Instant::now());
                assert!(c.is_some(), "clock should run once audio was consumed");
                let c = c.unwrap();
                assert!(
                    c >= MediaTime::ZERO - MediaTime::from_millis(5)
                        && c <= MediaTime::from_millis(160),
                    "{c:?}"
                );
            }
            Err(e) => eprintln!("skipping: no audio device ({e})"),
        }
    }

    #[test]
    fn timing_of_flushed_audio_is_ignored() {
        // Muted device, silent samples.
        match AudioOutput::open(None, 0.0, true) {
            Ok(out) => {
                let f = out.format();
                let block = vec![0.0f32; f.channels as usize * 4800];
                out.set_paused(false);
                assert!(out.write(&block, MediaTime::from_millis(100), 1.0) > 0);
                std::thread::sleep(Duration::from_millis(300));
                // Paused: the device stops popping, so nothing else publishes.
                out.set_paused(true);
                std::thread::sleep(Duration::from_millis(50));
                out.flush();
                // What a callback that popped just before the flush publishes
                // just after it.
                out.shared.timing.publish(0, 480, 1);
                out.write(&block, MediaTime::from_millis(1_100), 1.0);
                assert_eq!(out.clock(Instant::now()), None);
            }
            Err(e) => eprintln!("skipping: no audio device ({e})"),
        }
    }
}
