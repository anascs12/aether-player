//! Safe, narrow Rust interface to FFmpeg (and libass) for Aether Player.
//!
//! All FFmpeg access goes through a small C shim (`shim/aether_shim.c`) whose
//! ABI uses only plain structs we define, so this crate is independent of
//! FFmpeg's struct layouts. Every unsafe block in this crate relies on the
//! shim's documented contract: pointers it returns borrow from the object
//! they were obtained from and stay valid until that object is mutated or
//! dropped; owned objects are freed exactly once in `Drop`.

mod sys;

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::fmt;
use std::ptr::{self, NonNull};
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;

/// "No timestamp" sentinel used by FFmpeg.
pub const NOPTS: i64 = sys::AE_NOPTS;

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// An FFmpeg error code with its human-readable description.
#[derive(Clone, PartialEq, Eq)]
pub struct Error {
    pub code: i32,
    pub message: String,
}

impl Error {
    fn from_code(code: c_int) -> Self {
        let mut buf = [0 as c_char; 256];
        // SAFETY: buf is writable for its full length; ae_strerror NUL-terminates.
        unsafe { sys::ae_strerror(code, buf.as_mut_ptr(), buf.len()) };
        Self {
            code,
            message: cstr_lossy(buf.as_ptr()),
        }
    }
    fn custom(message: impl Into<String>) -> Self {
        Self {
            code: -1,
            message: message.into(),
        }
    }
    pub fn is_eof(&self) -> bool {
        self.code == codes().eof
    }
    pub fn is_again(&self) -> bool {
        self.code == codes().again
    }
    /// The operation was aborted through an [`Interrupt`].
    pub fn is_interrupted(&self) -> bool {
        self.code == codes().exit
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FFmpeg error {} ({})", self.code, self.message)
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

struct Codes {
    eof: i32,
    again: i32,
    exit: i32,
}
fn codes() -> &'static Codes {
    static C: OnceLock<Codes> = OnceLock::new();
    // SAFETY: pure functions returning constants.
    C.get_or_init(|| unsafe {
        Codes {
            eof: sys::ae_err_eof(),
            again: sys::ae_err_eagain(),
            exit: sys::ae_err_exit(),
        }
    })
}

fn check(code: c_int) -> Result<c_int> {
    if code < 0 {
        Err(Error::from_code(code))
    } else {
        Ok(code)
    }
}

fn cstr_lossy(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: callers pass NUL-terminated strings owned by FFmpeg/the shim.
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

fn fixed_str(buf: &[c_char]) -> String {
    // SAFETY: c_char and u8 have identical layout; we never read past the array.
    let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), buf.len()) };
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

fn opt_ts(v: i64) -> Option<i64> {
    (v != NOPTS).then_some(v)
}

fn to_cstring(s: &str) -> Result<CString> {
    CString::new(s).map_err(|_| Error::custom("string contains an interior NUL byte"))
}

// ---------------------------------------------------------------------------
// Global: logging, versions, capabilities
// ---------------------------------------------------------------------------

unsafe extern "C" fn log_bridge(level: c_int, line: *const c_char) {
    // Never unwind into C.
    let _ = std::panic::catch_unwind(|| {
        let msg = cstr_lossy(line);
        match level {
            ..=16 => tracing::error!(target: "ffmpeg", "{msg}"),
            17..=24 => tracing::warn!(target: "ffmpeg", "{msg}"),
            25..=32 => tracing::info!(target: "ffmpeg", "{msg}"),
            33..=40 => tracing::debug!(target: "ffmpeg", "{msg}"),
            _ => tracing::trace!(target: "ffmpeg", "{msg}"),
        }
    });
}

/// FFmpeg log verbosity forwarded to `tracing` (target `ffmpeg`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Quiet = -8,
    Error = 16,
    Warning = 24,
    Info = 32,
    Verbose = 40,
    Debug = 48,
}

pub fn set_log_level(level: LogLevel) {
    // SAFETY: log_bridge is a valid `extern "C"` function for the program lifetime.
    unsafe { sys::ae_set_log(Some(log_bridge), level as c_int) };
}

/// Library versions, e.g. "libavcodec 62.11.100, libavformat 62.3.100, ...".
pub fn versions() -> String {
    let mut buf = [0 as c_char; 512];
    // SAFETY: buf is writable for its length; result is NUL-terminated.
    unsafe { sys::ae_versions(buf.as_mut_ptr(), buf.len()) };
    cstr_lossy(buf.as_ptr())
}

/// The `./configure` line FFmpeg was built with.
pub fn configuration() -> String {
    // SAFETY: returns a static string.
    cstr_lossy(unsafe { sys::ae_ffmpeg_configuration() })
}

/// FFmpeg's licence for this build ("GPL version 2 or later", ...).
pub fn license() -> String {
    // SAFETY: returns a static string.
    cstr_lossy(unsafe { sys::ae_ffmpeg_license() })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaKind {
    Video,
    Audio,
    Subtitle,
    Attachment,
    Data,
    Unknown,
}

impl MediaKind {
    fn from_raw(k: i32) -> Self {
        match k {
            sys::AE_KIND_VIDEO => Self::Video,
            sys::AE_KIND_AUDIO => Self::Audio,
            sys::AE_KIND_SUBTITLE => Self::Subtitle,
            sys::AE_KIND_ATTACHMENT => Self::Attachment,
            sys::AE_KIND_DATA => Self::Data,
            _ => Self::Unknown,
        }
    }
    fn to_raw(self) -> i32 {
        match self {
            Self::Video => sys::AE_KIND_VIDEO,
            Self::Audio => sys::AE_KIND_AUDIO,
            Self::Subtitle => sys::AE_KIND_SUBTITLE,
            Self::Attachment => sys::AE_KIND_ATTACHMENT,
            Self::Data => sys::AE_KIND_DATA,
            Self::Unknown => 0,
        }
    }
}

/// Build-time capability discovery (used to generate the supported-format matrix).
pub mod caps {
    use super::*;

    #[derive(Debug, Clone)]
    pub struct CodecDesc {
        pub name: String,
        pub long_name: String,
        pub kind: MediaKind,
        pub hw_capable: bool,
    }

    #[derive(Debug, Clone)]
    pub struct DemuxerDesc {
        pub name: String,
        pub long_name: String,
        pub extensions: Vec<String>,
    }

    pub fn decoders() -> Vec<CodecDesc> {
        let mut out = Vec::new();
        let mut state: *mut c_void = ptr::null_mut();
        let mut d = sys::AeCodecDesc {
            name: ptr::null(),
            long_name: ptr::null(),
            kind: 0,
            hw_capable: 0,
        };
        // SAFETY: state starts NULL and is only touched by the iterator.
        while unsafe { sys::ae_next_decoder(&mut state, &mut d) } != 0 {
            out.push(CodecDesc {
                name: cstr_lossy(d.name),
                long_name: cstr_lossy(d.long_name),
                kind: MediaKind::from_raw(d.kind),
                hw_capable: d.hw_capable != 0,
            });
        }
        out
    }

    pub fn demuxers() -> Vec<DemuxerDesc> {
        let mut out = Vec::new();
        let mut state: *mut c_void = ptr::null_mut();
        let mut d = sys::AeDemuxerDesc {
            name: ptr::null(),
            long_name: ptr::null(),
            extensions: ptr::null(),
        };
        // SAFETY: as above.
        while unsafe { sys::ae_next_demuxer(&mut state, &mut d) } != 0 {
            let ext = cstr_lossy(d.extensions);
            out.push(DemuxerDesc {
                name: cstr_lossy(d.name),
                long_name: cstr_lossy(d.long_name),
                extensions: ext
                    .split(',')
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect(),
            });
        }
        out
    }

    pub fn input_protocols() -> Vec<String> {
        let mut out = Vec::new();
        let mut state: *mut c_void = ptr::null_mut();
        loop {
            // SAFETY: as above.
            let p = unsafe { sys::ae_next_input_protocol(&mut state) };
            if p.is_null() {
                break;
            }
            out.push(cstr_lossy(p));
        }
        out
    }

    pub fn hw_device_types() -> Vec<String> {
        let mut out = Vec::new();
        let mut state: c_int = 0;
        loop {
            // SAFETY: state starts at AV_HWDEVICE_TYPE_NONE (0).
            let p = unsafe { sys::ae_next_hw_device_type(&mut state) };
            if p.is_null() {
                break;
            }
            out.push(cstr_lossy(p));
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Basic value types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rational {
    pub num: i32,
    pub den: i32,
}

impl Rational {
    pub const fn new(num: i32, den: i32) -> Self {
        Self { num, den }
    }
    pub fn as_f64(self) -> f64 {
        if self.den == 0 {
            0.0
        } else {
            self.num as f64 / self.den as f64
        }
    }
    pub fn is_valid(self) -> bool {
        self.num != 0 && self.den != 0
    }
    /// Converts `ts` in this time base to microseconds (rounding to nearest).
    pub fn to_us(self, ts: i64) -> i64 {
        if self.den == 0 {
            return 0;
        }
        let n = ts as i128 * self.num as i128 * 1_000_000;
        let d = self.den as i128;
        let r = if n >= 0 {
            (n + d / 2) / d
        } else {
            (n - d / 2) / d
        };
        r.clamp(i64::MIN as i128 + 1, i64::MAX as i128) as i64
    }
    /// Converts microseconds into this time base.
    pub fn from_us(self, us: i64) -> i64 {
        if self.num == 0 {
            return 0;
        }
        let n = us as i128 * self.den as i128;
        let d = self.num as i128 * 1_000_000;
        let r = if n >= 0 {
            (n + d / 2) / d
        } else {
            (n - d / 2) / d
        };
        r.clamp(i64::MIN as i128 + 1, i64::MAX as i128) as i64
    }
}

/// H.273 colour description codes as carried by FFmpeg.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ColorInfo {
    /// 0 unspecified, 1 limited ("MPEG"), 2 full ("JPEG").
    pub range: i32,
    pub space: i32,
    pub primaries: i32,
    pub transfer: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Disposition {
    pub default: bool,
    pub forced: bool,
    pub hearing_impaired: bool,
    pub visual_impaired: bool,
    pub attached_pic: bool,
    pub comment: bool,
}

impl Disposition {
    fn from_raw(d: i32) -> Self {
        Self {
            default: d & sys::AE_DISP_DEFAULT != 0,
            forced: d & sys::AE_DISP_FORCED != 0,
            hearing_impaired: d & sys::AE_DISP_HEARING_IMPAIRED != 0,
            visual_impaired: d & sys::AE_DISP_VISUAL_IMPAIRED != 0,
            attached_pic: d & sys::AE_DISP_ATTACHED_PIC != 0,
            comment: d & sys::AE_DISP_COMMENT != 0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct StreamInfo {
    pub index: usize,
    pub kind: MediaKind,
    pub codec_id: i32,
    pub codec_name: String,
    pub codec_long_name: String,
    pub profile: String,
    pub time_base: Rational,
    pub start_time: Option<i64>,
    pub duration: Option<i64>,
    pub bit_rate: i64,
    pub nb_frames: i64,
    pub width: u32,
    pub height: u32,
    pub frame_rate: Option<Rational>,
    pub sample_aspect_ratio: Option<Rational>,
    pub sample_rate: u32,
    pub channels: u32,
    pub disposition: Disposition,
    pub bits_per_raw_sample: i32,
    pub color: ColorInfo,
    /// Clockwise rotation (0/90/180/270) to apply for display.
    pub rotation_deg: u32,
    pub subtitle_bitmap: bool,
    pub pix_fmt: String,
    pub sample_fmt: String,
    pub channel_layout: String,
    pub language: String,
    pub title: String,
}

#[derive(Debug, Clone)]
pub struct Chapter {
    pub start_us: i64,
    pub end_us: i64,
    pub title: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Attachment {
    pub stream: usize,
    pub filename: String,
    pub mimetype: String,
    pub data: Vec<u8>,
}

// ---------------------------------------------------------------------------
// Interrupts and input
// ---------------------------------------------------------------------------

/// Cancels blocking FFmpeg I/O (open, read, seek) from another thread.
#[derive(Debug, Clone, Default)]
pub struct Interrupt(Arc<AtomicI32>);

impl Interrupt {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn trigger(&self) {
        self.0.store(1, Ordering::Relaxed);
    }
    pub fn reset(&self) {
        self.0.store(0, Ordering::Relaxed);
    }
    pub fn is_triggered(&self) -> bool {
        self.0.load(Ordering::Relaxed) != 0
    }
    fn as_ptr(&self) -> *const i32 {
        self.0.as_ptr()
    }
}

#[derive(Debug, Clone, Default)]
pub struct OpenOptions {
    pub interrupt: Option<Interrupt>,
    pub io_timeout: Option<Duration>,
    pub reconnect: bool,
    pub user_agent: Option<String>,
    pub format_hint: Option<String>,
}

/// An opened media source (demuxer).
pub struct Input {
    ptr: NonNull<sys::AeInput>,
    // Keeps the interrupt flag alive while FFmpeg may read it.
    _interrupt: Option<Interrupt>,
}

// SAFETY: an AVFormatContext may be moved between threads; it is never shared
// (all mutation goes through &mut self on a single owner).
unsafe impl std::marker::Send for Input {}

impl fmt::Debug for Input {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Input")
            .field("format", &self.format_name())
            .finish()
    }
}

impl Input {
    pub fn open(url: &str, opts: &OpenOptions) -> Result<Self> {
        let url_c = to_cstring(url)?;
        let ua = opts.user_agent.as_deref().map(to_cstring).transpose()?;
        let hint = opts.format_hint.as_deref().map(to_cstring).transpose()?;
        let raw = sys::AeOpenOptions {
            interrupt_flag: opts
                .interrupt
                .as_ref()
                .map_or(ptr::null(), Interrupt::as_ptr),
            io_timeout_us: opts
                .io_timeout
                .map_or(0, |d| d.as_micros().min(i64::MAX as u128) as i64),
            reconnect: opts.reconnect as i32,
            user_agent: ua.as_ref().map_or(ptr::null(), |s| s.as_ptr()),
            format_hint: hint.as_ref().map_or(ptr::null(), |s| s.as_ptr()),
        };
        let mut out = ptr::null_mut();
        // SAFETY: all pointers are valid for the duration of the call; the
        // interrupt flag outlives the Input because we store a clone of it.
        check(unsafe { sys::ae_input_open(url_c.as_ptr(), &raw, &mut out) })?;
        let ptr = NonNull::new(out).ok_or_else(|| Error::custom("ae_input_open returned NULL"))?;
        Ok(Self {
            ptr,
            _interrupt: opts.interrupt.clone(),
        })
    }

    fn raw(&self) -> *const sys::AeInput {
        self.ptr.as_ptr()
    }

    /// Container duration in microseconds.
    pub fn duration_us(&self) -> Option<i64> {
        // SAFETY: valid input pointer.
        opt_ts(unsafe { sys::ae_input_duration_us(self.raw()) }).filter(|&d| d > 0)
    }
    pub fn start_time_us(&self) -> Option<i64> {
        // SAFETY: valid input pointer.
        opt_ts(unsafe { sys::ae_input_start_time_us(self.raw()) })
    }
    pub fn bit_rate(&self) -> i64 {
        // SAFETY: valid input pointer.
        unsafe { sys::ae_input_bit_rate(self.raw()) }
    }
    pub fn format_name(&self) -> String {
        // SAFETY: valid input pointer; returns a static string.
        cstr_lossy(unsafe { sys::ae_input_format_name(self.raw()) })
    }
    pub fn format_long_name(&self) -> String {
        // SAFETY: as above.
        cstr_lossy(unsafe { sys::ae_input_format_long_name(self.raw()) })
    }
    pub fn is_seekable(&self) -> bool {
        // SAFETY: valid input pointer.
        unsafe { sys::ae_input_is_seekable(self.raw()) != 0 }
    }
    pub fn nb_streams(&self) -> usize {
        // SAFETY: valid input pointer.
        unsafe { sys::ae_input_nb_streams(self.raw()) }.max(0) as usize
    }

    pub fn stream(&self, index: usize) -> Result<StreamInfo> {
        // SAFETY: AeStreamInfo is plain data; zeroed is a valid bit pattern.
        let mut s: sys::AeStreamInfo = unsafe { std::mem::zeroed() };
        // SAFETY: valid input pointer and writable output struct.
        check(unsafe { sys::ae_input_stream_info(self.raw(), index as i32, &mut s) })?;
        let fr = Rational::new(s.fr_num, s.fr_den);
        let sar = Rational::new(s.sar_num, s.sar_den);
        Ok(StreamInfo {
            index,
            kind: MediaKind::from_raw(s.kind),
            codec_id: s.codec_id,
            codec_name: fixed_str(&s.codec_name),
            codec_long_name: fixed_str(&s.codec_long_name),
            profile: fixed_str(&s.profile),
            time_base: Rational::new(s.tb_num, s.tb_den),
            start_time: opt_ts(s.start_time),
            duration: opt_ts(s.duration),
            bit_rate: s.bit_rate,
            nb_frames: s.nb_frames,
            width: s.width.max(0) as u32,
            height: s.height.max(0) as u32,
            frame_rate: fr.is_valid().then_some(fr),
            sample_aspect_ratio: sar.is_valid().then_some(sar),
            sample_rate: s.sample_rate.max(0) as u32,
            channels: s.channels.max(0) as u32,
            disposition: Disposition::from_raw(s.disposition),
            bits_per_raw_sample: s.bits_per_raw_sample,
            color: ColorInfo {
                range: s.color_range,
                space: s.color_space,
                primaries: s.color_primaries,
                transfer: s.color_trc,
            },
            rotation_deg: s.rotation_deg.rem_euclid(360) as u32,
            subtitle_bitmap: s.subtitle_bitmap != 0,
            pix_fmt: fixed_str(&s.pix_fmt),
            sample_fmt: fixed_str(&s.sample_fmt),
            channel_layout: fixed_str(&s.channel_layout),
            language: fixed_str(&s.language),
            title: fixed_str(&s.title),
        })
    }

    pub fn streams(&self) -> Vec<StreamInfo> {
        (0..self.nb_streams())
            .filter_map(|i| self.stream(i).ok())
            .collect()
    }

    pub fn best_stream(&mut self, kind: MediaKind, related: Option<usize>) -> Option<usize> {
        // SAFETY: valid input pointer.
        let r = unsafe {
            sys::ae_input_best_stream(
                self.ptr.as_ptr(),
                kind.to_raw(),
                related.map_or(-1, |r| r as i32),
            )
        };
        (r >= 0).then_some(r as usize)
    }

    /// Metadata of the container (`None`) or of one stream.
    pub fn metadata(&self, stream: Option<usize>) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut state = 0i32;
        let mut k = ptr::null();
        let mut v = ptr::null();
        let idx = stream.map_or(-1, |s| s as i32);
        // SAFETY: valid input pointer; returned strings borrow from the
        // dictionary and are copied immediately.
        while unsafe { sys::ae_input_metadata(self.raw(), idx, &mut state, &mut k, &mut v) } != 0 {
            out.push((cstr_lossy(k), cstr_lossy(v)));
        }
        out
    }

    pub fn chapters(&self) -> Vec<Chapter> {
        // SAFETY: valid input pointer.
        let n = unsafe { sys::ae_input_nb_chapters(self.raw()) };
        (0..n)
            .filter_map(|i| {
                let mut c = sys::AeChapter {
                    start_us: 0,
                    end_us: 0,
                    title: ptr::null(),
                };
                // SAFETY: i is in range; output struct is writable.
                (unsafe { sys::ae_input_chapter(self.raw(), i, &mut c) } >= 0).then(|| Chapter {
                    start_us: c.start_us,
                    end_us: c.end_us,
                    title: (!c.title.is_null()).then(|| cstr_lossy(c.title)),
                })
            })
            .collect()
    }

    pub fn attachments(&self) -> Vec<Attachment> {
        let mut out = Vec::new();
        for i in 0..self.nb_streams() {
            let (mut f, mut m, mut d, mut len) = (ptr::null(), ptr::null(), ptr::null(), 0i32);
            // SAFETY: valid pointers; data borrowed then copied.
            if unsafe {
                sys::ae_input_attachment(self.raw(), i as i32, &mut f, &mut m, &mut d, &mut len)
            } != 0
                && !d.is_null()
                && len > 0
            {
                // SAFETY: shim guarantees `len` readable bytes at `d`.
                let data = unsafe { std::slice::from_raw_parts(d, len as usize) }.to_vec();
                out.push(Attachment {
                    stream: i,
                    filename: cstr_lossy(f),
                    mimetype: cstr_lossy(m),
                    data,
                });
            }
        }
        out
    }

    pub fn set_discard(&mut self, stream: usize, discard: bool) {
        // SAFETY: valid input pointer; out-of-range indexes are ignored by the shim.
        unsafe { sys::ae_input_set_discard(self.ptr.as_ptr(), stream as i32, discard as i32) };
    }

    /// Reads the next packet. Returns `Ok(false)` at end of stream.
    pub fn read(&mut self, pkt: &mut Packet) -> Result<bool> {
        // SAFETY: both pointers valid and exclusively borrowed.
        match check(unsafe { sys::ae_input_read(self.ptr.as_ptr(), pkt.ptr.as_ptr()) }) {
            Ok(_) => Ok(true),
            Err(e) if e.is_eof() => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Seeks to the keyframe at or before `ts_us` (absolute media time).
    pub fn seek(&mut self, ts_us: i64, forward: bool) -> Result<()> {
        // SAFETY: valid input pointer.
        check(unsafe { sys::ae_input_seek(self.ptr.as_ptr(), ts_us, forward as i32) }).map(|_| ())
    }

    pub fn codec_params(&self, stream: usize) -> Result<CodecParams> {
        let mut out = ptr::null_mut();
        // SAFETY: valid input; output pointer writable.
        check(unsafe { sys::ae_codecpar_get(self.raw(), stream as i32, &mut out) })?;
        NonNull::new(out)
            .map(|ptr| CodecParams { ptr })
            .ok_or_else(|| Error::custom("codec params alloc failed"))
    }

    pub fn attached_pic(&self, stream: usize) -> Result<Packet> {
        let pkt = Packet::new()?;
        // SAFETY: valid pointers.
        check(unsafe { sys::ae_input_attached_pic(self.raw(), stream as i32, pkt.ptr.as_ptr()) })?;
        Ok(pkt)
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        let mut p = self.ptr.as_ptr();
        // SAFETY: we own the pointer; it's freed exactly once.
        unsafe { sys::ae_input_close(&mut p) };
    }
}

// ---------------------------------------------------------------------------
// Packets
// ---------------------------------------------------------------------------

/// A compressed packet (reference-counted by FFmpeg).
pub struct Packet {
    ptr: NonNull<sys::AePacket>,
}

// SAFETY: AVPacket buffers are reference counted and safe to move across threads.
unsafe impl std::marker::Send for Packet {}

#[derive(Debug, Clone, Copy)]
pub struct PacketInfo {
    pub stream_index: usize,
    pub pts: Option<i64>,
    pub dts: Option<i64>,
    pub duration: i64,
    pub pos: i64,
    pub size: usize,
    pub keyframe: bool,
    pub corrupt: bool,
}

impl fmt::Debug for Packet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.info().fmt(f)
    }
}

impl Packet {
    pub fn new() -> Result<Self> {
        // SAFETY: allocation; NULL checked below.
        let p = unsafe { sys::ae_packet_alloc() };
        NonNull::new(p)
            .map(|ptr| Self { ptr })
            .ok_or_else(|| Error::custom("out of memory"))
    }
    fn raw_info(&self) -> sys::AePacketInfo {
        // SAFETY: plain struct, zeroed is valid.
        let mut i: sys::AePacketInfo = unsafe { std::mem::zeroed() };
        // SAFETY: valid packet pointer.
        unsafe { sys::ae_packet_info(self.ptr.as_ptr(), &mut i) };
        i
    }
    pub fn info(&self) -> PacketInfo {
        let i = self.raw_info();
        PacketInfo {
            stream_index: i.stream_index.max(0) as usize,
            pts: opt_ts(i.pts),
            dts: opt_ts(i.dts),
            duration: i.duration,
            pos: i.pos,
            size: i.size.max(0) as usize,
            keyframe: i.keyframe != 0,
            corrupt: i.corrupt != 0,
        }
    }
    pub fn stream_index(&self) -> usize {
        self.raw_info().stream_index.max(0) as usize
    }
    pub fn size(&self) -> usize {
        self.raw_info().size.max(0) as usize
    }
    pub fn data(&self) -> &[u8] {
        let i = self.raw_info();
        if i.data.is_null() || i.size <= 0 {
            return &[];
        }
        // SAFETY: FFmpeg guarantees `size` readable bytes at `data` while the
        // packet is alive and unmodified (we hold &self).
        unsafe { std::slice::from_raw_parts(i.data, i.size as usize) }
    }
    pub fn unref(&mut self) {
        // SAFETY: valid packet pointer.
        unsafe { sys::ae_packet_unref(self.ptr.as_ptr()) };
    }
}

impl Drop for Packet {
    fn drop(&mut self) {
        let mut p = self.ptr.as_ptr();
        // SAFETY: owned pointer, freed once.
        unsafe { sys::ae_packet_free(&mut p) };
    }
}

// ---------------------------------------------------------------------------
// Frames
// ---------------------------------------------------------------------------

/// Memory layouts the renderer understands natively.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PixelLayout {
    Yuv420p,
    /// Full-range JPEG flavour of YUV420P.
    Yuvj420p,
    Nv12,
    Yuv420p10,
    P010,
    Rgba,
    Other,
}

impl PixelLayout {
    fn from_raw(v: i32) -> Self {
        match v {
            sys::AE_PIX_YUV420P => Self::Yuv420p,
            sys::AE_PIX_YUVJ420P => Self::Yuvj420p,
            sys::AE_PIX_NV12 => Self::Nv12,
            sys::AE_PIX_YUV420P10 => Self::Yuv420p10,
            sys::AE_PIX_P010 => Self::P010,
            sys::AE_PIX_RGBA => Self::Rgba,
            _ => Self::Other,
        }
    }
    fn to_raw(self) -> i32 {
        match self {
            Self::Yuv420p | Self::Yuvj420p => sys::AE_PIX_YUV420P,
            Self::Nv12 => sys::AE_PIX_NV12,
            Self::Yuv420p10 => sys::AE_PIX_YUV420P10,
            Self::P010 => sys::AE_PIX_P010,
            Self::Rgba => sys::AE_PIX_RGBA,
            Self::Other => sys::AE_PIX_OTHER,
        }
    }
    /// (plane count, bytes per sample)
    pub fn planes(self) -> (usize, usize) {
        match self {
            Self::Yuv420p | Self::Yuvj420p => (3, 1),
            Self::Yuv420p10 => (3, 2),
            Self::Nv12 => (2, 1),
            Self::P010 => (2, 2),
            Self::Rgba => (1, 4),
            Self::Other => (0, 0),
        }
    }
}

/// Traits of an FFmpeg pixel format (see [`VideoFrameInfo::av_format`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixFmtTraits {
    pub is_rgb: bool,
    /// Bits of the first component (8, 10, 12, 16...).
    pub depth: u32,
    pub has_alpha: bool,
}

/// Looks up the traits of a raw `AVPixelFormat` value.
pub fn pix_fmt_traits(av_format: i32) -> Option<PixFmtTraits> {
    let (mut rgb, mut depth, mut alpha) = (0, 0, 0);
    // SAFETY: plain out-pointers; unknown formats are rejected by the shim.
    let r = unsafe { sys::ae_pix_fmt_traits(av_format, &mut rgb, &mut depth, &mut alpha) };
    (r >= 0).then(|| PixFmtTraits {
        is_rgb: rgb != 0,
        depth: depth.max(0) as u32,
        has_alpha: alpha != 0,
    })
}

#[derive(Debug, Clone, Copy)]
pub struct VideoFrameInfo {
    pub width: u32,
    pub height: u32,
    pub layout: PixelLayout,
    pub av_format: i32,
    pub color: ColorInfo,
    pub sample_aspect_ratio: Option<Rational>,
    pub interlaced: bool,
    pub top_field_first: bool,
    pub keyframe: bool,
    /// Decoder time base.
    pub pts: Option<i64>,
    pub duration: i64,
}

#[derive(Debug, Clone, Copy)]
pub struct AudioFrameInfo {
    pub pts: Option<i64>,
    pub nb_samples: usize,
    pub sample_rate: u32,
    pub channels: u32,
}

/// A borrowed image plane.
#[derive(Debug, Clone, Copy)]
pub struct Plane<'a> {
    pub data: &'a [u8],
    pub stride: usize,
    pub rows: usize,
}

/// A decoded audio or video frame (reference-counted by FFmpeg).
pub struct Frame {
    ptr: NonNull<sys::AeFrame>,
}

// SAFETY: AVFrame buffers are reference counted and may move between threads.
unsafe impl std::marker::Send for Frame {}
// SAFETY: all &self methods only read frame data.
unsafe impl Sync for Frame {}

impl fmt::Debug for Frame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Frame").finish_non_exhaustive()
    }
}

impl Frame {
    pub fn new() -> Result<Self> {
        // SAFETY: allocation; NULL checked.
        let p = unsafe { sys::ae_frame_alloc() };
        NonNull::new(p)
            .map(|ptr| Self { ptr })
            .ok_or_else(|| Error::custom("out of memory"))
    }

    /// A new reference to the same buffers.
    pub fn try_clone(&self) -> Result<Self> {
        let f = Self::new()?;
        // SAFETY: both pointers valid.
        check(unsafe { sys::ae_frame_ref(f.ptr.as_ptr(), self.ptr.as_ptr()) })?;
        Ok(f)
    }

    pub fn unref(&mut self) {
        // SAFETY: valid pointer.
        unsafe { sys::ae_frame_unref(self.ptr.as_ptr()) };
    }

    fn raw_video(&self) -> sys::AeVideoFrameInfo {
        // SAFETY: plain struct, zero is valid.
        let mut i: sys::AeVideoFrameInfo = unsafe { std::mem::zeroed() };
        // SAFETY: valid frame pointer.
        unsafe { sys::ae_video_frame_info(self.ptr.as_ptr(), &mut i) };
        i
    }

    pub fn video_info(&self) -> VideoFrameInfo {
        let i = self.raw_video();
        let sar = Rational::new(i.sar_num, i.sar_den);
        VideoFrameInfo {
            width: i.width.max(0) as u32,
            height: i.height.max(0) as u32,
            layout: PixelLayout::from_raw(i.layout),
            av_format: i.av_format,
            color: ColorInfo {
                range: i.color_range,
                space: i.color_space,
                primaries: i.color_primaries,
                transfer: i.color_trc,
            },
            sample_aspect_ratio: sar.is_valid().then_some(sar),
            interlaced: i.interlaced != 0,
            top_field_first: i.top_field_first != 0,
            keyframe: i.keyframe != 0,
            pts: opt_ts(i.pts),
            duration: i.duration,
        }
    }

    /// Image planes for the native layouts (empty for [`PixelLayout::Other`]
    /// or frames with negative strides — convert those first).
    pub fn planes(&self) -> Vec<Plane<'_>> {
        let i = self.raw_video();
        let layout = PixelLayout::from_raw(i.layout);
        let (count, _) = layout.planes();
        let h = i.height.max(0) as usize;
        let ch = h.div_ceil(2);
        let mut out = Vec::with_capacity(count);
        for p in 0..count {
            let rows = if p == 0 { h } else { ch };
            let stride = i.linesize[p];
            if stride <= 0 || i.data[p].is_null() {
                return Vec::new();
            }
            let stride = stride as usize;
            // SAFETY: FFmpeg allocates at least stride*rows bytes per plane
            // for these layouts; the slice lives as long as &self.
            let data = unsafe { std::slice::from_raw_parts(i.data[p], stride * rows) };
            out.push(Plane { data, stride, rows });
        }
        out
    }

    pub fn audio_info(&self) -> AudioFrameInfo {
        let mut i = sys::AeAudioFrameInfo {
            pts: 0,
            nb_samples: 0,
            sample_rate: 0,
            channels: 0,
        };
        // SAFETY: valid frame pointer.
        unsafe { sys::ae_audio_frame_info(self.ptr.as_ptr(), &mut i) };
        AudioFrameInfo {
            pts: opt_ts(i.pts),
            nb_samples: i.nb_samples.max(0) as usize,
            sample_rate: i.sample_rate.max(0) as u32,
            channels: i.channels.max(0) as u32,
        }
    }

    /// Encodes this video frame as a still image file (`width`/`height` 0 = native size).
    pub fn write_image(
        &self,
        format: ImageFormat,
        width: u32,
        height: u32,
        path: &std::path::Path,
    ) -> Result<()> {
        let codec = to_cstring(match format {
            ImageFormat::Png => "png",
            ImageFormat::Jpeg => "mjpeg",
        })?;
        let p = to_cstring(&path.to_string_lossy())?;
        // SAFETY: valid frame and NUL-terminated strings.
        check(unsafe {
            sys::ae_write_image(
                self.ptr.as_ptr(),
                codec.as_ptr(),
                width as i32,
                height as i32,
                p.as_ptr(),
            )
        })
        .map(|_| ())
    }

    pub fn set_pts(&mut self, pts: Option<i64>) {
        // SAFETY: valid frame pointer.
        unsafe { sys::ae_frame_set_pts(self.ptr.as_ptr(), pts.unwrap_or(NOPTS)) };
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        let mut p = self.ptr.as_ptr();
        // SAFETY: owned pointer, freed once.
        unsafe { sys::ae_frame_free(&mut p) };
    }
}

/// Converts frames between pixel layouts/sizes (swscale), caching its context.
pub struct VideoConverter {
    cache: *mut sys::AeSws,
}
// SAFETY: the SwsContext is owned exclusively by this value.
unsafe impl std::marker::Send for VideoConverter {}

impl fmt::Debug for VideoConverter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("VideoConverter")
    }
}

impl Default for VideoConverter {
    fn default() -> Self {
        Self {
            cache: ptr::null_mut(),
        }
    }
}

impl VideoConverter {
    /// Converts `src` into `layout` at `width`×`height` (0 = source size).
    pub fn convert(
        &mut self,
        src: &Frame,
        layout: PixelLayout,
        width: u32,
        height: u32,
        dst: &mut Frame,
    ) -> Result<()> {
        // SAFETY: cache is either NULL or owned by us; frames are valid.
        check(unsafe {
            sys::ae_video_convert(
                &mut self.cache,
                src.ptr.as_ptr(),
                layout.to_raw(),
                width as i32,
                height as i32,
                dst.ptr.as_ptr(),
            )
        })
        .map(|_| ())
    }
}

impl Drop for VideoConverter {
    fn drop(&mut self) {
        // SAFETY: owned (possibly NULL) pointer.
        unsafe { sys::ae_sws_free(&mut self.cache) };
    }
}

// ---------------------------------------------------------------------------
// Decoders
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct DecoderOptions {
    /// 0 = automatic.
    pub threads: u32,
    pub hwaccel: bool,
    /// Specific FFmpeg hw device type name, e.g. "vaapi"; `None` = platform default order.
    pub hw_device: Option<String>,
    pub low_delay: bool,
    pub skip_loop_filter: bool,
    /// Character set of text subtitles (FFmpeg/iconv name); `None` = UTF-8.
    pub sub_charenc: Option<String>,
}

/// An owned copy of a stream's codec parameters, enough to (re)open a decoder
/// without the demuxer — used for hardware→software fallback.
pub struct CodecParams {
    ptr: NonNull<sys::AeCodecPar>,
}
// SAFETY: an owned AVCodecParameters copy with no shared state.
unsafe impl std::marker::Send for CodecParams {}
// SAFETY: only read after creation.
unsafe impl Sync for CodecParams {}

impl fmt::Debug for CodecParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CodecParams")
    }
}

impl Drop for CodecParams {
    fn drop(&mut self) {
        let mut p = self.ptr.as_ptr();
        // SAFETY: owned pointer, freed once.
        unsafe { sys::ae_codecpar_free(&mut p) };
    }
}

/// Still-image formats for screenshots and thumbnails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Receive {
    Frame,
    /// Feed more packets.
    Again,
    /// Fully drained.
    Eof,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendStatus {
    Accepted,
    /// Receive frames first, then resend the same packet.
    Full,
}

pub struct Decoder {
    ptr: NonNull<sys::AeDecoder>,
}

// SAFETY: an AVCodecContext may be moved across threads when not shared.
unsafe impl std::marker::Send for Decoder {}

impl fmt::Debug for Decoder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Decoder")
            .field("name", &self.name())
            .field("hw", &self.hw_name())
            .finish()
    }
}

impl Decoder {
    pub fn open(input: &Input, stream: usize, opts: &DecoderOptions) -> Result<Self> {
        Self::open_params(&input.codec_params(stream)?, opts)
    }

    pub fn open_params(params: &CodecParams, opts: &DecoderOptions) -> Result<Self> {
        let dev = opts.hw_device.as_deref().map(to_cstring).transpose()?;
        let enc = opts.sub_charenc.as_deref().map(to_cstring).transpose()?;
        let raw = sys::AeDecoderOptions {
            threads: opts.threads.min(64) as i32,
            hwaccel: opts.hwaccel as i32,
            hw_device: dev.as_ref().map_or(ptr::null(), |s| s.as_ptr()),
            low_delay: opts.low_delay as i32,
            skip_loop_filter: opts.skip_loop_filter as i32,
            sub_charenc: enc.as_ref().map_or(ptr::null(), |s| s.as_ptr()),
        };
        let mut out = ptr::null_mut();
        // SAFETY: valid params and options for the duration of the call.
        check(unsafe { sys::ae_decoder_open_par(params.ptr.as_ptr(), &raw, &mut out) })?;
        NonNull::new(out)
            .map(|ptr| Self { ptr })
            .ok_or_else(|| Error::custom("decoder open returned NULL"))
    }

    pub fn name(&self) -> String {
        // SAFETY: valid pointer; static string.
        cstr_lossy(unsafe { sys::ae_decoder_name(self.ptr.as_ptr()) })
    }

    /// Hardware device type in use (after the first hardware frame), e.g. "vaapi".
    pub fn hw_name(&self) -> Option<String> {
        // SAFETY: valid pointer; static string or NULL.
        let p = unsafe { sys::ae_decoder_hw_name(self.ptr.as_ptr()) };
        (!p.is_null()).then(|| cstr_lossy(p))
    }

    pub fn hw_failures(&self) -> u32 {
        // SAFETY: valid pointer.
        unsafe { sys::ae_decoder_hw_failed(self.ptr.as_ptr()) }.max(0) as u32
    }

    pub fn dims(&self) -> (u32, u32) {
        let (mut w, mut h) = (0, 0);
        // SAFETY: valid pointer, writable outputs.
        unsafe { sys::ae_decoder_dims(self.ptr.as_ptr(), &mut w, &mut h) };
        (w.max(0) as u32, h.max(0) as u32)
    }

    pub fn subtitle_header(&self) -> Vec<u8> {
        let mut len = 0;
        // SAFETY: valid pointer; returned buffer has `len` bytes owned by the codec context.
        let p = unsafe { sys::ae_decoder_subtitle_header(self.ptr.as_ptr(), &mut len) };
        if p.is_null() || len <= 0 {
            return Vec::new();
        }
        // SAFETY: see above; copied immediately.
        unsafe { std::slice::from_raw_parts(p, len as usize) }.to_vec()
    }

    /// Sends a packet (`None` starts draining).
    pub fn send(&mut self, pkt: Option<&Packet>) -> Result<SendStatus> {
        let p = pkt.map_or(ptr::null(), |p| p.ptr.as_ptr().cast_const());
        // SAFETY: valid decoder and (optional) packet.
        match check(unsafe { sys::ae_decoder_send(self.ptr.as_ptr(), p) }) {
            Ok(_) => Ok(SendStatus::Accepted),
            Err(e) if e.is_again() => Ok(SendStatus::Full),
            // Sending after draining started: treat as an accepted no-op.
            Err(e) if e.is_eof() => Ok(SendStatus::Accepted),
            Err(e) => Err(e),
        }
    }

    pub fn receive(&mut self, frame: &mut Frame) -> Result<Receive> {
        // SAFETY: valid decoder and frame.
        match check(unsafe { sys::ae_decoder_receive(self.ptr.as_ptr(), frame.ptr.as_ptr()) }) {
            Ok(_) => Ok(Receive::Frame),
            Err(e) if e.is_again() => Ok(Receive::Again),
            Err(e) if e.is_eof() => Ok(Receive::Eof),
            Err(e) => Err(e),
        }
    }

    pub fn flush(&mut self) {
        // SAFETY: valid decoder.
        unsafe { sys::ae_decoder_flush(self.ptr.as_ptr()) };
    }

    /// Decodes a subtitle packet (`None` drains).
    pub fn decode_subtitle(&mut self, pkt: Option<&Packet>) -> Result<Option<Subtitle>> {
        let p = pkt.map_or(ptr::null(), |p| p.ptr.as_ptr().cast_const());
        let mut out = ptr::null_mut();
        // SAFETY: valid decoder, packet and output pointer.
        let r = check(unsafe { sys::ae_decoder_decode_subtitle(self.ptr.as_ptr(), p, &mut out) })?;
        Ok(if r > 0 {
            NonNull::new(out).map(|ptr| Subtitle { ptr })
        } else {
            None
        })
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        let mut p = self.ptr.as_ptr();
        // SAFETY: owned pointer, freed once.
        unsafe { sys::ae_decoder_close(&mut p) };
    }
}

// ---------------------------------------------------------------------------
// Subtitles (decoded)
// ---------------------------------------------------------------------------

pub struct Subtitle {
    ptr: NonNull<sys::AeSubtitle>,
}
// SAFETY: owned plain data.
unsafe impl std::marker::Send for Subtitle {}

impl fmt::Debug for Subtitle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Subtitle")
            .field("info", &self.info())
            .finish()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SubtitleInfo {
    pub pts_us: Option<i64>,
    pub start_ms: i64,
    /// `None` when the end is signalled by a later (possibly empty) subtitle.
    pub end_ms: Option<i64>,
    pub nb_rects: usize,
}

/// One region of a decoded subtitle.
#[derive(Debug, Clone)]
pub enum SubtitleRect {
    /// RGBA8 (straight alpha) image positioned on the video canvas.
    Bitmap {
        x: i32,
        y: i32,
        w: u32,
        h: u32,
        rgba: Vec<u8>,
    },
    Text(String),
    /// Matroska-style ASS event line.
    Ass(String),
}

impl Subtitle {
    pub fn info(&self) -> SubtitleInfo {
        let mut i = sys::AeSubtitleInfo {
            pts_us: 0,
            start_ms: 0,
            end_ms: 0,
            nb_rects: 0,
        };
        // SAFETY: valid pointer.
        unsafe { sys::ae_subtitle_info(self.ptr.as_ptr(), &mut i) };
        SubtitleInfo {
            pts_us: opt_ts(i.pts_us),
            start_ms: i.start_ms,
            end_ms: (i.end_ms >= 0).then_some(i.end_ms),
            nb_rects: i.nb_rects.max(0) as usize,
        }
    }

    pub fn rects(&self) -> Vec<SubtitleRect> {
        let n = self.info().nb_rects;
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            // SAFETY: plain struct, zero valid.
            let mut r: sys::AeSubtitleRect = unsafe { std::mem::zeroed() };
            // SAFETY: valid pointer, i < nb_rects.
            if unsafe { sys::ae_subtitle_rect(self.ptr.as_ptr(), i as i32, &mut r) } < 0 {
                continue;
            }
            match r.kind {
                sys::AE_SUB_BITMAP
                    if r.w > 0 && r.h > 0 && !r.indices.is_null() && !r.palette.is_null() =>
                {
                    let (w, h, ls) = (r.w as usize, r.h as usize, r.linesize.max(r.w) as usize);
                    let ncol = r.nb_colors.clamp(0, 256) as usize;
                    // SAFETY: FFmpeg provides linesize*h index bytes and nb_colors palette entries.
                    let idx = unsafe { std::slice::from_raw_parts(r.indices, ls * h) };
                    // SAFETY: see above.
                    let pal = unsafe { std::slice::from_raw_parts(r.palette, ncol) };
                    let mut rgba = Vec::with_capacity(w * h * 4);
                    for y in 0..h {
                        for &ix in &idx[y * ls..y * ls + w] {
                            let argb = pal.get(ix as usize).copied().unwrap_or(0);
                            rgba.extend_from_slice(&[
                                (argb >> 16) as u8,
                                (argb >> 8) as u8,
                                argb as u8,
                                (argb >> 24) as u8,
                            ]);
                        }
                    }
                    out.push(SubtitleRect::Bitmap {
                        x: r.x,
                        y: r.y,
                        w: w as u32,
                        h: h as u32,
                        rgba,
                    });
                }
                sys::AE_SUB_TEXT if !r.text.is_null() => {
                    out.push(SubtitleRect::Text(cstr_lossy(r.text)))
                }
                sys::AE_SUB_ASS if !r.ass.is_null() => {
                    out.push(SubtitleRect::Ass(cstr_lossy(r.ass)))
                }
                _ => {}
            }
        }
        out
    }
}

impl Drop for Subtitle {
    fn drop(&mut self) {
        let mut p = self.ptr.as_ptr();
        // SAFETY: owned pointer.
        unsafe { sys::ae_subtitle_free(&mut p) };
    }
}

// ---------------------------------------------------------------------------
// Audio: resampler and filter graph
// ---------------------------------------------------------------------------

/// Converts any decoded audio frame to interleaved `f32` at a fixed rate/channel count.
pub struct Resampler {
    ptr: NonNull<sys::AeResampler>,
    channels: usize,
}
// SAFETY: owned SwrContext.
unsafe impl std::marker::Send for Resampler {}

impl fmt::Debug for Resampler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Resampler")
            .field("channels", &self.channels)
            .finish()
    }
}

impl Resampler {
    pub fn new(out_rate: u32, out_channels: u16) -> Result<Self> {
        let mut out = ptr::null_mut();
        // SAFETY: output pointer valid.
        check(unsafe { sys::ae_resampler_new(out_rate as i32, out_channels as i32, &mut out) })?;
        NonNull::new(out)
            .map(|ptr| Self {
                ptr,
                channels: out_channels as usize,
            })
            .ok_or_else(|| Error::custom("resampler alloc failed"))
    }

    /// Appends converted samples of `frame` (or flushed tail if `None`) to `out`.
    /// Returns samples per channel appended.
    pub fn convert(&mut self, frame: Option<&Frame>, out: &mut Vec<f32>) -> Result<usize> {
        let cap = match frame {
            // SAFETY: valid pointers.
            Some(f) => unsafe { sys::ae_resampler_out_capacity(self.ptr.as_ptr(), f.ptr.as_ptr()) }
                .max(0) as usize,
            None => 4096,
        };
        let start = out.len();
        out.resize(start + cap * self.channels, 0.0);
        let fp = frame.map_or(ptr::null(), |f| f.ptr.as_ptr().cast_const());
        // SAFETY: out has room for `cap` interleaved samples per channel.
        let r = unsafe {
            sys::ae_resampler_convert(self.ptr.as_ptr(), fp, out[start..].as_mut_ptr(), cap as i32)
        };
        match check(r) {
            Ok(n) => {
                out.truncate(start + n as usize * self.channels);
                Ok(n as usize)
            }
            Err(e) => {
                out.truncate(start);
                Err(e)
            }
        }
    }
}

impl Drop for Resampler {
    fn drop(&mut self) {
        let mut p = self.ptr.as_ptr();
        // SAFETY: owned pointer.
        unsafe { sys::ae_resampler_free(&mut p) };
    }
}

/// An FFmpeg filter graph over interleaved `f32` audio (e.g. `atempo=1.5`).
pub struct AudioFilter {
    ptr: NonNull<sys::AeAFilter>,
    channels: usize,
}
// SAFETY: owned graph.
unsafe impl std::marker::Send for AudioFilter {}

impl fmt::Debug for AudioFilter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AudioFilter")
    }
}

impl AudioFilter {
    pub fn new(rate: u32, channels: u16, desc: &str) -> Result<Self> {
        let d = to_cstring(desc)?;
        let mut out = ptr::null_mut();
        // SAFETY: valid inputs/outputs.
        check(unsafe { sys::ae_afilter_new(rate as i32, channels as i32, d.as_ptr(), &mut out) })?;
        NonNull::new(out)
            .map(|ptr| Self {
                ptr,
                channels: channels as usize,
            })
            .ok_or_else(|| Error::custom("filter alloc failed"))
    }

    /// Pushes interleaved samples (empty slice = end of stream).
    pub fn push(&mut self, samples: &[f32]) -> Result<()> {
        let n = samples.len() / self.channels;
        let p = if samples.is_empty() {
            ptr::null()
        } else {
            samples.as_ptr()
        };
        // SAFETY: `samples` holds n*channels floats.
        check(unsafe { sys::ae_afilter_push(self.ptr.as_ptr(), p, n as i32) }).map(|_| ())
    }

    /// Appends all currently available output to `out`; returns samples per channel.
    pub fn pull(&mut self, out: &mut Vec<f32>) -> Result<usize> {
        let mut total = 0;
        loop {
            let chunk = 2048;
            let start = out.len();
            out.resize(start + chunk * self.channels, 0.0);
            // SAFETY: out has room for `chunk` interleaved samples per channel.
            let r = unsafe {
                sys::ae_afilter_pull(self.ptr.as_ptr(), out[start..].as_mut_ptr(), chunk as i32)
            };
            let n = match check(r) {
                Ok(n) => n as usize,
                Err(e) => {
                    out.truncate(start);
                    return Err(e);
                }
            };
            out.truncate(start + n * self.channels);
            total += n;
            if n < chunk {
                return Ok(total);
            }
        }
    }
}

impl Drop for AudioFilter {
    fn drop(&mut self) {
        let mut p = self.ptr.as_ptr();
        // SAFETY: owned pointer.
        unsafe { sys::ae_afilter_free(&mut p) };
    }
}

/// An FFmpeg video filter graph (e.g. deinterlacing with `bwdif`).
pub struct VideoFilter {
    ptr: NonNull<sys::AeVFilter>,
}
// SAFETY: owned graph.
unsafe impl std::marker::Send for VideoFilter {}

impl fmt::Debug for VideoFilter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("VideoFilter")
    }
}

impl VideoFilter {
    /// Creates a graph whose input matches `first` (format, size, aspect).
    pub fn new(first: &Frame, time_base: Rational, desc: &str) -> Result<Self> {
        let d = to_cstring(desc)?;
        let mut out = ptr::null_mut();
        // SAFETY: valid frame/desc pointers.
        check(unsafe {
            sys::ae_vfilter_new(
                first.ptr.as_ptr(),
                time_base.num,
                time_base.den,
                d.as_ptr(),
                &mut out,
            )
        })?;
        NonNull::new(out)
            .map(|ptr| Self { ptr })
            .ok_or_else(|| Error::custom("filter alloc failed"))
    }
    /// Pushes a frame (its buffers move into the graph; `frame` is left empty).
    pub fn push(&mut self, frame: Option<&mut Frame>) -> Result<()> {
        let p = frame.map_or(ptr::null_mut(), |f| f.ptr.as_ptr());
        // SAFETY: valid graph; frame optional.
        check(unsafe { sys::ae_vfilter_push(self.ptr.as_ptr(), p) }).map(|_| ())
    }
    /// Pulls a filtered frame. `Ok(false)` when none is ready.
    pub fn pull(&mut self, out: &mut Frame) -> Result<bool> {
        // SAFETY: valid graph and frame.
        match check(unsafe { sys::ae_vfilter_pull(self.ptr.as_ptr(), out.ptr.as_ptr()) }) {
            Ok(_) => Ok(true),
            Err(e) if e.is_again() || e.is_eof() => Ok(false),
            Err(e) => Err(e),
        }
    }
}

impl Drop for VideoFilter {
    fn drop(&mut self) {
        let mut p = self.ptr.as_ptr();
        // SAFETY: owned pointer.
        unsafe { sys::ae_vfilter_free(&mut p) };
    }
}

// ---------------------------------------------------------------------------
// libass
// ---------------------------------------------------------------------------

/// Whether this build can render ASS/SSA (and styled text subtitles) with libass.
pub fn libass_available() -> bool {
    // SAFETY: pure function.
    unsafe { sys::ae_ass_available() != 0 }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AssStyle {
    pub font_name: String,
    /// Script pixels at PlayResY = 288 (FFmpeg's default header).
    pub font_size: f64,
    pub primary_rgba: u32,
    pub outline_rgba: u32,
    pub back_rgba: u32,
    pub outline: f64,
    pub shadow: f64,
    pub bold: bool,
    pub margin_v: i32,
    /// Draw an opaque box behind the text instead of an outline.
    pub boxed: bool,
}

/// A libass library + renderer. Not thread-safe; keep it (and its tracks) on one thread.
pub struct AssRenderer {
    ptr: NonNull<sys::AeAss>,
}
// SAFETY: may be moved to another thread as a whole.
unsafe impl std::marker::Send for AssRenderer {}

impl fmt::Debug for AssRenderer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AssRenderer")
    }
}

/// One rendered glyph-run bitmap: an alpha mask tinted with `rgba`.
#[derive(Debug, Clone, Copy)]
pub struct AssImage<'a> {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub stride: usize,
    /// Straight RGBA, A = opacity.
    pub rgba: [u8; 4],
    pub alpha: &'a [u8],
}

impl AssRenderer {
    pub fn new() -> Option<Self> {
        // SAFETY: allocation; NULL when libass is unavailable.
        NonNull::new(unsafe { sys::ae_ass_new() }).map(|ptr| Self { ptr })
    }

    /// `line_position`: 0 = default (bottom) … 100 = top.
    pub fn configure(
        &mut self,
        style: Option<&AssStyle>,
        font_scale: f64,
        force_all: bool,
        line_position: f64,
    ) {
        let font = style.and_then(|s| CString::new(s.font_name.as_str()).ok());
        let raw = style.map(|s| sys::AeAssStyle {
            font_name: font.as_ref().map_or(ptr::null(), |f| f.as_ptr()),
            font_size: s.font_size,
            primary_rgba: s.primary_rgba,
            outline_rgba: s.outline_rgba,
            back_rgba: s.back_rgba,
            outline: s.outline,
            shadow: s.shadow,
            bold: s.bold as i32,
            margin_v: s.margin_v,
            border_style: if s.boxed { 3 } else { 1 },
        });
        // SAFETY: pointers are valid for the call; the shim copies the font
        // name into storage it owns before handing the style to libass.
        unsafe {
            sys::ae_ass_configure(
                self.ptr.as_ptr(),
                raw.as_ref().map_or(ptr::null(), |r| r as *const _),
                font_scale,
                force_all as i32,
                line_position,
            )
        };
    }

    pub fn add_font(&mut self, name: &str, data: &[u8]) {
        let Ok(n) = CString::new(name) else { return };
        // SAFETY: libass copies the font data.
        unsafe {
            sys::ae_ass_add_font(
                self.ptr.as_ptr(),
                n.as_ptr(),
                data.as_ptr(),
                data.len() as i32,
            )
        };
    }

    pub fn new_track(&mut self, header: &[u8], native_ass: bool) -> Option<AssTrack> {
        // SAFETY: header readable for its length; libass copies it.
        let p = unsafe {
            sys::ae_ass_track_new(
                self.ptr.as_ptr(),
                header.as_ptr(),
                header.len() as i32,
                native_ass as i32,
            )
        };
        NonNull::new(p).map(|ptr| AssTrack { ptr })
    }

    /// Renders `track` at `now_ms` on a `w`×`h` canvas, calling `sink` for
    /// each image. Returns libass's change indicator (0 = unchanged).
    pub fn render(
        &mut self,
        track: &mut AssTrack,
        w: u32,
        h: u32,
        now_ms: i64,
        mut sink: impl FnMut(AssImage<'_>),
    ) -> i32 {
        let mut changed = 0;
        // SAFETY: valid renderer/track; images stay valid until the next render
        // call, which cannot happen while we hold &mut self.
        let mut it = unsafe {
            sys::ae_ass_render(
                self.ptr.as_ptr(),
                track.ptr.as_ptr(),
                w as i32,
                h as i32,
                now_ms,
                &mut changed,
            )
        };
        while !it.is_null() {
            // SAFETY: plain struct.
            let mut img: sys::AeAssImage = unsafe { std::mem::zeroed() };
            // SAFETY: `it` came from ae_ass_render/ae_ass_image_next.
            it = unsafe { sys::ae_ass_image_next(it, &mut img) };
            if img.w <= 0 || img.h <= 0 || img.bitmap.is_null() {
                continue;
            }
            let stride = img.stride.max(img.w) as usize;
            // SAFETY: libass bitmaps hold stride*h bytes.
            let alpha = unsafe { std::slice::from_raw_parts(img.bitmap, stride * img.h as usize) };
            let c = img.color;
            sink(AssImage {
                x: img.dst_x,
                y: img.dst_y,
                w: img.w as u32,
                h: img.h as u32,
                stride,
                rgba: [
                    (c >> 24) as u8,
                    (c >> 16) as u8,
                    (c >> 8) as u8,
                    255 - (c & 0xff) as u8,
                ],
                alpha,
            });
        }
        changed
    }
}

impl Drop for AssRenderer {
    fn drop(&mut self) {
        let mut p = self.ptr.as_ptr();
        // SAFETY: owned pointer, freed once. Tracks hold a pointer to the
        // ASS_Library, so owners must drop every AssTrack before this value
        // (documented on AssTrack; the engine declares tracks before the
        // renderer so struct drop order enforces it).
        unsafe { sys::ae_ass_free(&mut p) };
    }
}

/// An ASS event track. Must be dropped before the [`AssRenderer`] that created it.
pub struct AssTrack {
    ptr: NonNull<sys::AeAssTrack>,
}
// SAFETY: moved together with its renderer.
unsafe impl std::marker::Send for AssTrack {}

impl fmt::Debug for AssTrack {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AssTrack")
    }
}

impl AssTrack {
    pub fn add_event(&mut self, line: &str, start_ms: i64, duration_ms: i64) {
        let Ok(l) = CString::new(line) else { return };
        // SAFETY: valid track; libass copies the line.
        unsafe { sys::ae_ass_track_add(self.ptr.as_ptr(), l.as_ptr(), start_ms, duration_ms) };
    }
    pub fn clear(&mut self) {
        // SAFETY: valid track.
        unsafe { sys::ae_ass_track_clear(self.ptr.as_ptr()) };
    }
}

impl Drop for AssTrack {
    fn drop(&mut self) {
        let mut p = self.ptr.as_ptr();
        // SAFETY: owned pointer.
        unsafe { sys::ae_ass_track_free(&mut p) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rational_conversions_round_trip() {
        let tb = Rational::new(1, 90_000);
        assert_eq!(tb.to_us(90_000), 1_000_000);
        assert_eq!(tb.from_us(1_000_000), 90_000);
        let tb = Rational::new(1001, 30_000);
        assert_eq!(tb.to_us(30), 1_001_000);
        assert_eq!(tb.to_us(-30), -1_001_000);
        assert_eq!(Rational::new(1, 0).to_us(5), 0);
    }

    #[test]
    fn versions_and_caps_are_reported() {
        assert!(versions().contains("libavcodec"));
        assert!(caps::decoders().iter().any(|d| d.name == "h264"));
        assert!(caps::demuxers().iter().any(|d| d.name.contains("matroska")));
        assert!(caps::input_protocols().iter().any(|p| p == "file"));
    }

    #[test]
    fn missing_file_reports_error() {
        let e = Input::open("/nonexistent/aether-test.mkv", &OpenOptions::default()).unwrap_err();
        assert!(e.code < 0);
        assert!(!e.message.is_empty());
    }
}
