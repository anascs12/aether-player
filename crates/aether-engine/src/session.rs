//! Per-media session state shared by the demux, decode and presentation
//! threads, plus probing (opening an input and describing its tracks).

use crate::config::EngineConfig;
use crate::frame::VideoFrame;
use crate::queue::{FrameQueue, PacketQueue, lock};
use crate::subs::{ExternalSub, SubtitleState};
use crate::sync::MasterClock;
use aether_audio::AudioOutput;
use aether_core::media::MediaSource;
use aether_core::player::{
    AudioDsp, Chapter, Deinterlace, Event, MediaInfo, TrackId, TrackInfo, TrackKind,
    language_matches,
};
use aether_core::time::MediaTime;
use aether_ffmpeg::{
    CodecParams, Decoder, DecoderOptions, Frame, Input, Interrupt, MediaKind, OpenOptions,
    PixelLayout, Rational, Receive, StreamInfo, VideoConverter, pix_fmt_traits,
};
use crossbeam_channel::Sender;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Called after events are queued, to wake the UI thread.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// Non-blocking event delivery to the UI.
#[derive(Clone)]
pub(crate) struct EventSink {
    tx: Sender<Event>,
    waker: Waker,
}

impl EventSink {
    pub(crate) fn new(tx: Sender<Event>, waker: Waker) -> Self {
        Self { tx, waker }
    }

    pub(crate) fn emit(&self, ev: Event) {
        if let Err(e) = self.tx.try_send(ev) {
            // The UI drains every frame; a full queue means it is stalled.
            // Position/stat updates are disposable, anything else is logged.
            if !matches!(e.into_inner(), Event::Position { .. } | Event::Stats(_)) {
                tracing::warn!("event queue full; dropping an event");
            }
        }
        (self.waker)();
    }

    pub(crate) fn wake(&self) {
        (self.waker)();
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct SeekReq {
    pub target: MediaTime,
    pub serial: u64,
}

/// An externally added audio file, decoded by its own demuxer.
#[derive(Debug)]
pub(crate) struct ExtAudio {
    pub id: TrackId,
    pub info: StreamInfo,
    pub params: CodecParams,
    pub start_us: i64,
}

/// An external audio input waiting to be adopted by the demux thread.
pub(crate) struct PendingInput {
    pub id: TrackId,
    pub input: Input,
    pub stream: usize,
    pub time_base: Rational,
    pub start_us: i64,
}

#[derive(Debug, Default)]
pub(crate) struct Counters {
    pub frames_decoded: AtomicU64,
    pub frames_presented: AtomicU64,
    pub frames_dropped: AtomicU64,
}

/// State shared by all threads of one playback session.
pub(crate) struct Shared {
    pub abort: AtomicBool,
    pub interrupt: Interrupt,
    /// Seek generation; packets and frames carry the serial they belong to.
    pub serial: AtomicU64,
    pub seek: Mutex<Option<SeekReq>>,
    /// Exact-seek target for a serial: decoders discard output before it.
    pub exact: Mutex<(u64, Option<MediaTime>)>,
    pub video_q: PacketQueue,
    pub audio_q: PacketQueue,
    pub frames: FrameQueue,
    pub streams: Vec<StreamInfo>,
    pub params: Vec<Option<CodecParams>>,
    pub start_us: i64,
    pub is_network: bool,
    pub video_stream: Option<usize>,
    pub audio_sel: Mutex<Option<TrackId>>,
    pub sub_sel: Mutex<Option<TrackId>>,
    /// Bumped whenever the audio/subtitle selection changes.
    pub routing_gen: AtomicU64,
    pub ext_audio: Mutex<Vec<Arc<ExtAudio>>>,
    pub pending_inputs: Mutex<Vec<PendingInput>>,
    pub audio_out: Mutex<Option<Arc<AudioOutput>>>,
    /// Held while checking the serial and writing to the device, and while
    /// flushing it, so stale samples cannot slip in after a seek.
    pub audio_gate: Mutex<()>,
    pub clock: Mutex<MasterClock>,
    pub speed_bits: AtomicU64,
    pub pitch_correction: AtomicBool,
    pub deinterlace: Mutex<Deinterlace>,
    pub deint_gen: AtomicU64,
    pub dsp: Mutex<AudioDsp>,
    pub dsp_gen: AtomicU64,
    pub sub_delay_us: AtomicI64,
    pub subs: Mutex<SubtitleState>,
    pub cover: Option<Arc<VideoFrame>>,
    pub demux_eof: AtomicBool,
    pub video_eof_serial: AtomicU64,
    pub audio_eof_serial: AtomicU64,
    /// A decoder could not be opened: treat that stream as finished.
    pub video_dead: AtomicBool,
    pub audio_dead: AtomicBool,
    pub last_video_end_us: AtomicI64,
    pub last_audio_end_us: AtomicI64,
    pub hw_decoder: Mutex<Option<Option<String>>>,
    pub frame_ids: AtomicU64,
    pub counters: Counters,
    pub hwaccel: bool,
    pub decoder_threads: u32,
    pub max_queue_bytes: usize,
    pub caching_us: i64,
    pub events: EventSink,
}

impl Shared {
    pub(crate) fn serial(&self) -> u64 {
        self.serial.load(Ordering::Acquire)
    }
    pub(crate) fn aborted(&self) -> bool {
        self.abort.load(Ordering::Relaxed)
    }
    pub(crate) fn speed(&self) -> f64 {
        f64::from_bits(self.speed_bits.load(Ordering::Relaxed))
    }
    pub(crate) fn output(&self) -> Option<Arc<AudioOutput>> {
        lock(&self.audio_out).clone()
    }
    pub(crate) fn exact_target(&self, serial: u64) -> Option<MediaTime> {
        let g = lock(&self.exact);
        if g.0 == serial { g.1 } else { None }
    }
    pub(crate) fn audio_selected(&self) -> bool {
        lock(&self.audio_sel).is_some() && !self.audio_dead.load(Ordering::Relaxed)
    }
    pub(crate) fn warn(&self, msg: impl Into<String>) {
        let m = msg.into();
        tracing::warn!("{m}");
        self.events.emit(Event::Warning(m));
    }
}

/// Result of probing a source on the opener thread.
pub(crate) struct Opened {
    pub input: Input,
    pub info: MediaInfo,
    pub streams: Vec<StreamInfo>,
    pub params: Vec<Option<CodecParams>>,
    pub start_us: i64,
    pub video_stream: Option<usize>,
    pub audio_stream: Option<usize>,
    pub cover: Option<VideoFrame>,
    pub fonts: Vec<(String, Vec<u8>)>,
    pub externals: Vec<ExternalSub>,
    pub audio_out: Option<Result<AudioOutput, String>>,
    pub interrupt: Interrupt,
}

/// Converts a frame in a layout the renderer cannot sample into the closest
/// one it can (8-bit 4:2:0, 10-bit 4:2:0 or RGBA).
pub(crate) fn normalize_frame(
    frame: Frame,
    conv: &mut VideoConverter,
) -> aether_ffmpeg::Result<(Frame, aether_ffmpeg::VideoFrameInfo)> {
    let info = frame.video_info();
    if info.layout != PixelLayout::Other {
        return Ok((frame, info));
    }
    let target = match pix_fmt_traits(info.av_format) {
        Some(t) if t.is_rgb || t.has_alpha => PixelLayout::Rgba,
        Some(t) if t.depth > 8 => PixelLayout::Yuv420p10,
        _ => PixelLayout::Yuv420p,
    };
    let mut dst = Frame::new()?;
    conv.convert(&frame, target, info.width, info.height, &mut dst)?;
    let dinfo = dst.video_info();
    Ok((dst, dinfo))
}

fn fps_label(r: Rational) -> String {
    let f = r.as_f64();
    if (f - f.round()).abs() < 0.005 {
        format!("{} fps", f.round())
    } else {
        format!("{f:.3} fps")
    }
}

fn channels_label(s: &StreamInfo) -> String {
    match s.channels {
        1 => "Mono".into(),
        2 => "Stereo".into(),
        6 if s.channel_layout.starts_with("5.1") => "5.1".into(),
        8 if s.channel_layout.starts_with("7.1") => "7.1".into(),
        n => format!("{n} ch"),
    }
}

pub(crate) fn track_from(s: &StreamInfo) -> Option<TrackInfo> {
    let kind = match s.kind {
        MediaKind::Video if !s.disposition.attached_pic => TrackKind::Video,
        MediaKind::Audio => TrackKind::Audio,
        MediaKind::Subtitle => TrackKind::Subtitle,
        _ => return None,
    };
    let details = match kind {
        TrackKind::Video => {
            let mut d = format!("{}×{}", s.width, s.height);
            if let Some(r) = s.frame_rate.filter(|r| r.is_valid()) {
                d.push_str(" · ");
                d.push_str(&fps_label(r));
            }
            if s.bits_per_raw_sample > 8 {
                d.push_str(&format!(" · {}-bit", s.bits_per_raw_sample));
            }
            match s.color.transfer {
                16 => d.push_str(" · HDR10"),
                18 => d.push_str(" · HLG"),
                _ => {}
            }
            d
        }
        TrackKind::Audio => {
            let khz = s.sample_rate as f64 / 1000.0;
            let rate = if khz.fract() == 0.0 {
                format!("{khz:.0} kHz")
            } else {
                format!("{khz:.1} kHz")
            };
            format!("{rate} · {}", channels_label(s))
        }
        TrackKind::Subtitle => if s.subtitle_bitmap {
            "image-based"
        } else {
            "text"
        }
        .into(),
    };
    let nonempty = |v: &str| (!v.trim().is_empty() && v != "und").then(|| v.trim().to_owned());
    Some(TrackInfo {
        id: TrackId::Embedded(s.index),
        kind,
        codec: s.codec_name.clone(),
        codec_long: s.codec_long_name.clone(),
        language: nonempty(&s.language),
        title: nonempty(&s.title),
        default: s.disposition.default,
        forced: s.disposition.forced,
        hearing_impaired: s.disposition.hearing_impaired,
        details,
        bit_rate: (s.bit_rate > 0).then_some(s.bit_rate as u64),
    })
}

/// Picks the audio track: a preferred language first, then the stream
/// flagged default, then FFmpeg's best guess.
pub(crate) fn pick_audio(
    tracks: &[TrackInfo],
    preferred: &[String],
    best: Option<usize>,
) -> Option<TrackId> {
    let audio: Vec<&TrackInfo> = tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Audio)
        .collect();
    for pref in preferred {
        if let Some(t) = audio.iter().find(|t| {
            t.language
                .as_deref()
                .is_some_and(|l| language_matches(l, pref))
        }) {
            return Some(t.id);
        }
    }
    if let Some(b) = best
        && audio.iter().any(|t| t.id == TrackId::Embedded(b))
    {
        // FFmpeg's choice already honours the default flag; keep it unless
        // another track is flagged default and it is not.
        let bt = audio.iter().find(|t| t.id == TrackId::Embedded(b));
        if bt.is_some_and(|t| t.default) || !audio.iter().any(|t| t.default) {
            return Some(TrackId::Embedded(b));
        }
    }
    audio
        .iter()
        .find(|t| t.default)
        .or(audio.first())
        .map(|t| t.id)
}

/// Picks the subtitle track: preferred languages first; otherwise, when
/// subtitles are enabled by default, forced → default-flagged → external.
pub(crate) fn pick_subtitle(
    tracks: &[TrackInfo],
    preferred: &[String],
    enabled_by_default: bool,
) -> Option<TrackId> {
    let subs: Vec<&TrackInfo> = tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Subtitle)
        .collect();
    for pref in preferred {
        if let Some(t) = subs.iter().find(|t| {
            t.language
                .as_deref()
                .is_some_and(|l| language_matches(l, pref))
        }) {
            return Some(t.id);
        }
    }
    if !enabled_by_default {
        return None;
    }
    subs.iter()
        .find(|t| t.forced)
        .or_else(|| subs.iter().find(|t| t.default))
        .or_else(|| subs.iter().find(|t| matches!(t.id, TrackId::External(_))))
        .map(|t| t.id)
}

fn decode_cover(input: &Input, stream: usize) -> Option<VideoFrame> {
    let pkt = input.attached_pic(stream).ok()?;
    let mut dec = Decoder::open(input, stream, &DecoderOptions::default()).ok()?;
    dec.send(Some(&pkt)).ok()?;
    let _ = dec.send(None);
    let mut frame = Frame::new().ok()?;
    if dec.receive(&mut frame).ok()? != Receive::Frame {
        return None;
    }
    let (frame, info) = normalize_frame(frame, &mut VideoConverter::default()).ok()?;
    Some(VideoFrame {
        layout: info.layout,
        width: info.width,
        height: info.height,
        color: info.color,
        sample_aspect_ratio: info.sample_aspect_ratio,
        pts: MediaTime::ZERO,
        duration: MediaTime::ZERO,
        rotation: 0,
        id: u64::MAX,
        serial: 0,
        frame,
    })
}

fn is_font(a: &aether_ffmpeg::Attachment) -> bool {
    let m = a.mimetype.to_ascii_lowercase();
    let f = a.filename.to_ascii_lowercase();
    m.contains("font")
        || m.contains("truetype")
        || m.contains("opentype")
        || [".ttf", ".otf", ".ttc"].iter().any(|e| f.ends_with(e))
}

/// Opens and describes `source`. Runs on a throwaway thread because opening
/// a network stream can block for seconds (it is cancelled via `interrupt`).
pub(crate) fn probe(
    source: &MediaSource,
    cfg: &EngineConfig,
    interrupt: Interrupt,
    open_audio: Option<Option<String>>,
) -> Result<Opened, String> {
    let opts = OpenOptions {
        interrupt: Some(interrupt.clone()),
        io_timeout: source.is_network().then_some(cfg.network_timeout),
        reconnect: cfg.network_reconnect,
        user_agent: cfg.user_agent.clone(),
        format_hint: None,
    };
    let name = source.display_name();
    let mut input = Input::open(&source.to_ffmpeg_url(), &opts).map_err(|e| {
        if e.is_interrupted() {
            "Opening was cancelled.".to_owned()
        } else {
            format!("Could not open “{name}”: {e}")
        }
    })?;
    let streams = input.streams();
    let start_us = input.start_time_us().unwrap_or(0).max(0);
    let params: Vec<Option<CodecParams>> = (0..streams.len())
        .map(|i| input.codec_params(i).ok())
        .collect();

    let video_stream = input
        .best_stream(MediaKind::Video, None)
        .filter(|&i| !streams[i].disposition.attached_pic)
        .or_else(|| {
            streams
                .iter()
                .find(|s| s.kind == MediaKind::Video && !s.disposition.attached_pic)
                .map(|s| s.index)
        });
    let best_audio = input.best_stream(MediaKind::Audio, video_stream);
    let tracks: Vec<TrackInfo> = streams.iter().filter_map(track_from).collect();
    let audio_stream = match pick_audio(&tracks, &cfg.preferred_audio_languages, best_audio) {
        Some(TrackId::Embedded(i)) => Some(i),
        _ => None,
    };
    if video_stream.is_none() && audio_stream.is_none() {
        return Err(format!("“{name}” contains no playable audio or video."));
    }
    let cover_stream = streams
        .iter()
        .find(|s| s.disposition.attached_pic)
        .map(|s| s.index);
    let cover = if video_stream.is_none() {
        cover_stream.and_then(|i| decode_cover(&input, i))
    } else {
        None
    };

    let metadata = input.metadata(None);
    let title = metadata
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("title"))
        .map(|(_, v)| v.trim().to_owned())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| name.clone());
    let chapters = input
        .chapters()
        .into_iter()
        .enumerate()
        .map(|(i, c)| Chapter {
            start: MediaTime::from_micros((c.start_us - start_us).max(0)),
            end: MediaTime::from_micros((c.end_us - start_us).max(0)),
            title: c
                .title
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| format!("Chapter {}", i + 1)),
        })
        .collect();
    let video_size = video_stream.map(|i| {
        let s = &streams[i];
        let sar = s
            .sample_aspect_ratio
            .filter(|r| r.num > 0 && r.den > 0)
            .map_or(1.0, |r| r.as_f64());
        let w = (s.width as f64 * sar).round().max(1.0) as u32;
        if s.rotation_deg % 180 == 90 {
            (s.height, w)
        } else {
            (w, s.height)
        }
    });
    let duration = input
        .duration_us()
        .filter(|&d| d > 0)
        .map(MediaTime::from_micros);
    let mut fonts = Vec::new();
    let mut font_bytes = 0usize;
    for a in input.attachments().into_iter().filter(is_font) {
        font_bytes += a.data.len();
        if font_bytes > 64 << 20 {
            tracing::warn!("embedded fonts exceed 64 MiB; ignoring the rest");
            break;
        }
        fonts.push((a.filename, a.data));
    }

    // Sidecar subtitles ("Movie.srt", "Movie.en.srt"...) next to local files.
    let mut externals = Vec::new();
    if cfg.subtitles.auto_load
        && let Some(path) = source.as_path()
        && let Some(dir) = path.parent()
    {
        let candidates: Vec<_> = std::fs::read_dir(dir)
            .map(|rd| rd.flatten().take(5000).map(|e| e.path()).collect())
            .unwrap_or_default();
        let vs = video_size.unwrap_or((1280, 720));
        for (n, sub) in aether_core::media::find_external_subtitles(path, &candidates)
            .into_iter()
            .take(8)
            .enumerate()
        {
            match crate::subs::load_external(
                &sub,
                TrackId::External(n),
                &cfg.subtitles.encoding,
                vs,
            ) {
                Ok(e) => externals.push(e),
                Err(e) => tracing::warn!("could not load {}: {e}", sub.display()),
            }
        }
    }
    let mut all_tracks = tracks;
    all_tracks.extend(externals.iter().map(|e| e.info.clone()));

    let info = MediaInfo {
        title,
        container: input.format_name(),
        container_long: input.format_long_name(),
        duration,
        bit_rate: (input.bit_rate() > 0).then_some(input.bit_rate() as u64),
        seekable: input.is_seekable() && duration.is_some(),
        tracks: all_tracks,
        chapters,
        metadata,
        video_size,
        has_cover_art: cover.is_some(),
    };
    let audio_out = match (audio_stream, open_audio) {
        (Some(_), Some(dev)) => Some(
            AudioOutput::open(dev.as_deref(), cfg.volume, cfg.muted).map_err(|e| e.to_string()),
        ),
        _ => None,
    };
    Ok(Opened {
        input,
        info,
        streams,
        params,
        start_us,
        video_stream,
        audio_stream,
        cover,
        fonts,
        externals,
        audio_out,
        interrupt,
    })
}

/// Builds the shared state for an opened input.
pub(crate) fn make_shared(
    o: &mut Opened,
    cfg: &EngineConfig,
    out: Option<Arc<AudioOutput>>,
    is_network: bool,
    speed: f64,
    events: EventSink,
) -> Arc<Shared> {
    let mut subs = SubtitleState::new(&cfg.subtitles, &o.fonts);
    subs.externals = std::mem::take(&mut o.externals);
    let big = o
        .video_stream
        .is_some_and(|i| o.streams[i].width * o.streams[i].height > 1920 * 1088);
    let mut dsp = cfg.dsp.clone();
    dsp.replaygain_db = crate::config::replaygain_db(cfg.replaygain, &o.info.metadata);
    let mut clock = MasterClock::new(MediaTime::ZERO, Instant::now());
    clock.set_speed(speed, Instant::now());
    Arc::new(Shared {
        abort: AtomicBool::new(false),
        interrupt: o.interrupt.clone(),
        serial: AtomicU64::new(1),
        seek: Mutex::new(None),
        exact: Mutex::new((1, None)),
        video_q: PacketQueue::default(),
        audio_q: PacketQueue::default(),
        // Fewer queued pictures above 1080p keeps 4K memory use bounded.
        frames: FrameQueue::new(if big { 3 } else { 6 }),
        streams: o.streams.clone(),
        params: std::mem::take(&mut o.params),
        start_us: o.start_us,
        is_network,
        video_stream: o.video_stream,
        audio_sel: Mutex::new(o.audio_stream.map(TrackId::Embedded)),
        sub_sel: Mutex::new(None),
        routing_gen: AtomicU64::new(1),
        ext_audio: Mutex::new(Vec::new()),
        pending_inputs: Mutex::new(Vec::new()),
        audio_out: Mutex::new(out),
        audio_gate: Mutex::new(()),
        clock: Mutex::new(clock),
        speed_bits: AtomicU64::new(speed.to_bits()),
        pitch_correction: AtomicBool::new(cfg.pitch_correction),
        deinterlace: Mutex::new(cfg.deinterlace),
        deint_gen: AtomicU64::new(0),
        dsp: Mutex::new(dsp),
        dsp_gen: AtomicU64::new(0),
        sub_delay_us: AtomicI64::new(0),
        subs: Mutex::new(subs),
        cover: o.cover.take().map(Arc::new),
        demux_eof: AtomicBool::new(false),
        video_eof_serial: AtomicU64::new(0),
        audio_eof_serial: AtomicU64::new(0),
        video_dead: AtomicBool::new(false),
        audio_dead: AtomicBool::new(false),
        last_video_end_us: AtomicI64::new(0),
        last_audio_end_us: AtomicI64::new(0),
        hw_decoder: Mutex::new(None),
        frame_ids: AtomicU64::new(1),
        counters: Counters::default(),
        hwaccel: cfg.hwaccel,
        decoder_threads: cfg.decoder_threads,
        max_queue_bytes: cfg.max_queue_bytes,
        caching_us: if is_network {
            cfg.network_caching.as_micros() as i64
        } else {
            0
        },
        events,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(id: usize, kind: TrackKind, lang: Option<&str>, default: bool, forced: bool) -> TrackInfo {
        TrackInfo {
            id: TrackId::Embedded(id),
            kind,
            codec: String::new(),
            codec_long: String::new(),
            language: lang.map(str::to_owned),
            title: None,
            default,
            forced,
            hearing_impaired: false,
            details: String::new(),
            bit_rate: None,
        }
    }

    #[test]
    fn audio_selection_prefers_language_then_default() {
        let tracks = vec![
            t(1, TrackKind::Audio, Some("eng"), false, false),
            t(2, TrackKind::Audio, Some("fre"), true, false),
        ];
        assert_eq!(
            pick_audio(&tracks, &["fr".into()], Some(1)),
            Some(TrackId::Embedded(2))
        );
        assert_eq!(
            pick_audio(&tracks, &[], Some(1)),
            Some(TrackId::Embedded(2)),
            "default flag beats FFmpeg's guess"
        );
        assert_eq!(
            pick_audio(&tracks, &["de".into()], Some(2)),
            Some(TrackId::Embedded(2))
        );
        assert_eq!(pick_audio(&[], &[], None), None);
    }

    #[test]
    fn subtitle_selection_rules() {
        let mut tracks = vec![
            t(3, TrackKind::Subtitle, Some("eng"), false, false),
            t(4, TrackKind::Subtitle, Some("jpn"), false, false),
        ];
        assert_eq!(pick_subtitle(&tracks, &[], true), None, "nothing flagged");
        assert_eq!(
            pick_subtitle(&tracks, &["ja".into()], false),
            Some(TrackId::Embedded(4))
        );
        tracks[0].default = true;
        assert_eq!(
            pick_subtitle(&tracks, &[], true),
            Some(TrackId::Embedded(3))
        );
        assert_eq!(pick_subtitle(&tracks, &[], false), None);
        tracks[1].forced = true;
        assert_eq!(
            pick_subtitle(&tracks, &[], true),
            Some(TrackId::Embedded(4))
        );
        let mut ext = t(0, TrackKind::Subtitle, None, false, false);
        ext.id = TrackId::External(0);
        assert_eq!(pick_subtitle(&[ext], &[], true), Some(TrackId::External(0)));
    }
}
