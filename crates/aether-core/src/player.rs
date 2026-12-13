//! The command/event protocol between the UI and the playback engine, plus
//! the descriptive types (tracks, media info, picture settings) both share.

use crate::media::MediaSource;
use crate::state::PlaybackState;
use crate::time::MediaTime;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Identifies a track: an embedded stream index or an external file slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TrackId {
    Embedded(usize),
    /// Index into the list of externally added subtitle/audio files.
    External(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TrackKind {
    Video,
    Audio,
    Subtitle,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackInfo {
    pub id: TrackId,
    pub kind: TrackKind,
    pub codec: String,
    pub codec_long: String,
    pub language: Option<String>,
    pub title: Option<String>,
    pub default: bool,
    pub forced: bool,
    pub hearing_impaired: bool,
    /// e.g. "1920×1080 · 23.976 fps" or "48 kHz · 5.1" or "image-based".
    pub details: String,
    pub bit_rate: Option<u64>,
}

impl TrackInfo {
    /// Human label: "English — Commentary (AAC 5.1)".
    pub fn label(&self, ordinal: usize) -> String {
        let mut s = match (&self.language, &self.title) {
            (Some(l), Some(t)) => format!("{} — {t}", language_name(l)),
            (Some(l), None) => language_name(l),
            (None, Some(t)) => t.clone(),
            (None, None) => format!("Track {}", ordinal + 1),
        };
        if self.forced {
            s.push_str(" · Forced");
        }
        if self.hearing_impaired {
            s.push_str(" · SDH");
        }
        if let TrackId::External(_) = self.id {
            s.push_str(" · External");
        }
        s
    }
}

/// English names for common ISO-639-1/2 codes (falls back to the code).
pub fn language_name(code: &str) -> String {
    let c = code.to_ascii_lowercase();
    let name = match c.as_str() {
        "en" | "eng" => "English",
        "fr" | "fre" | "fra" => "French",
        "de" | "ger" | "deu" => "German",
        "es" | "spa" => "Spanish",
        "it" | "ita" => "Italian",
        "pt" | "por" => "Portuguese",
        "ru" | "rus" => "Russian",
        "ja" | "jpn" => "Japanese",
        "zh" | "chi" | "zho" => "Chinese",
        "ko" | "kor" => "Korean",
        "ar" | "ara" => "Arabic",
        "hi" | "hin" => "Hindi",
        "ur" | "urd" => "Urdu",
        "nl" | "dut" | "nld" => "Dutch",
        "sv" | "swe" => "Swedish",
        "no" | "nor" => "Norwegian",
        "da" | "dan" => "Danish",
        "fi" | "fin" => "Finnish",
        "pl" | "pol" => "Polish",
        "tr" | "tur" => "Turkish",
        "he" | "heb" => "Hebrew",
        "el" | "gre" | "ell" => "Greek",
        "cs" | "cze" | "ces" => "Czech",
        "hu" | "hun" => "Hungarian",
        "ro" | "rum" | "ron" => "Romanian",
        "uk" | "ukr" => "Ukrainian",
        "th" | "tha" => "Thai",
        "vi" | "vie" => "Vietnamese",
        "id" | "ind" => "Indonesian",
        "fa" | "per" | "fas" => "Persian",
        "bn" | "ben" => "Bengali",
        "ta" | "tam" => "Tamil",
        "und" => "Undetermined",
        _ => return code.to_owned(),
    };
    name.to_owned()
}

/// Does `lang` (a track tag) satisfy preference `pref` ("en" matches "eng")?
pub fn language_matches(lang: &str, pref: &str) -> bool {
    let (a, b) = (lang.to_ascii_lowercase(), pref.to_ascii_lowercase());
    a == b || language_name(&a).eq_ignore_ascii_case(&language_name(&b)) && language_name(&a) != a
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chapter {
    pub start: MediaTime,
    pub end: MediaTime,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct MediaInfo {
    pub title: String,
    pub container: String,
    pub container_long: String,
    pub duration: Option<MediaTime>,
    pub bit_rate: Option<u64>,
    pub seekable: bool,
    pub tracks: Vec<TrackInfo>,
    pub chapters: Vec<Chapter>,
    /// Container tags (title, artist, album, date...).
    pub metadata: Vec<(String, String)>,
    pub video_size: Option<(u32, u32)>,
    pub has_cover_art: bool,
}

impl MediaInfo {
    pub fn tracks_of(&self, kind: TrackKind) -> impl Iterator<Item = &TrackInfo> {
        self.tracks.iter().filter(move |t| t.kind == kind)
    }
    pub fn tag(&self, key: &str) -> Option<&str> {
        self.metadata
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.as_str())
    }
    pub fn is_audio_only(&self) -> bool {
        !self.tracks.iter().any(|t| t.kind == TrackKind::Video)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SeekMode {
    /// Decode to the exact target (slower, frame accurate).
    #[default]
    Exact,
    /// Jump to the nearest preceding keyframe (fast scrubbing).
    Keyframe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AspectMode {
    #[default]
    Auto,
    Ratio(u32, u32),
    /// Stretch to fill the view.
    Fill,
}

impl AspectMode {
    pub const PRESETS: &[(&str, AspectMode)] = &[
        ("Auto", AspectMode::Auto),
        ("16:9", AspectMode::Ratio(16, 9)),
        ("4:3", AspectMode::Ratio(4, 3)),
        ("21:9", AspectMode::Ratio(21, 9)),
        ("2.35:1", AspectMode::Ratio(235, 100)),
        ("1.85:1", AspectMode::Ratio(185, 100)),
        ("1:1", AspectMode::Ratio(1, 1)),
        ("Fill window", AspectMode::Fill),
    ];
}

/// Picture adjustments applied on the GPU at presentation time.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PictureSettings {
    pub aspect: AspectMode,
    /// Crop as fractions of each edge (left, top, right, bottom), 0..0.45.
    pub crop: [f32; 4],
    /// 1.0 = fit.
    pub zoom: f32,
    /// Additional clockwise rotation in degrees (0/90/180/270).
    pub rotation: u32,
    pub flip_h: bool,
    pub flip_v: bool,
    /// -1..1, 0 = neutral.
    pub brightness: f32,
    /// 0..2, 1 = neutral.
    pub contrast: f32,
    /// 0..2, 1 = neutral.
    pub saturation: f32,
    /// 0.1..3, 1 = neutral.
    pub gamma: f32,
    /// Hue rotation in degrees, -180..180.
    pub hue: f32,
}

impl Default for PictureSettings {
    fn default() -> Self {
        Self {
            aspect: AspectMode::Auto,
            crop: [0.0; 4],
            zoom: 1.0,
            rotation: 0,
            flip_h: false,
            flip_v: false,
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            gamma: 1.0,
            hue: 0.0,
        }
    }
}

impl PictureSettings {
    pub fn sanitized(mut self) -> Self {
        let fix =
            |v: f32, lo: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(lo, hi) } else { d };
        for c in &mut self.crop {
            *c = fix(*c, 0.0, 0.45, 0.0);
        }
        self.zoom = fix(self.zoom, 0.25, 8.0, 1.0);
        self.rotation = (self.rotation / 90 * 90) % 360;
        self.brightness = fix(self.brightness, -1.0, 1.0, 0.0);
        self.contrast = fix(self.contrast, 0.0, 2.0, 1.0);
        self.saturation = fix(self.saturation, 0.0, 2.0, 1.0);
        self.gamma = fix(self.gamma, 0.1, 3.0, 1.0);
        self.hue = fix(self.hue, -180.0, 180.0, 0.0);
        self
    }
    pub fn color_is_neutral(&self) -> bool {
        self.brightness == 0.0
            && self.contrast == 1.0
            && self.saturation == 1.0
            && self.gamma == 1.0
            && self.hue == 0.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Deinterlace {
    /// Deinterlace frames flagged as interlaced.
    #[default]
    Auto,
    Off,
    /// Deinterlace everything.
    On,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ChannelMode {
    #[default]
    Stereo,
    Mono,
    Swap,
    Left,
    Right,
}

/// Audio DSP parameters applied in the output stage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioDsp {
    pub eq_enabled: bool,
    /// Gain in dB for the 10 ISO bands (31 Hz … 16 kHz), -12..12.
    pub eq_bands: [f32; 10],
    /// Pre-amp in dB.
    pub eq_preamp: f32,
    /// -1 (left) … 1 (right).
    pub balance: f32,
    pub channel_mode: ChannelMode,
    /// Dynamic loudness normalisation.
    pub normalize: bool,
    /// Static gain from ReplayGain tags, in dB (computed by the engine).
    pub replaygain_db: f32,
}

impl Default for AudioDsp {
    fn default() -> Self {
        Self {
            eq_enabled: false,
            eq_bands: [0.0; 10],
            eq_preamp: 0.0,
            balance: 0.0,
            channel_mode: ChannelMode::Stereo,
            normalize: false,
            replaygain_db: 0.0,
        }
    }
}

/// Commands the UI sends to the engine.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Open {
        source: MediaSource,
        start_at: Option<MediaTime>,
        autoplay: bool,
    },
    Play,
    Pause,
    TogglePause,
    Stop,
    Seek {
        target: MediaTime,
        mode: SeekMode,
    },
    SeekRelative {
        delta: MediaTime,
        mode: SeekMode,
    },
    /// Advance one frame while paused.
    StepFrame,
    SetVolume(f32),
    SetMuted(bool),
    SetSpeed(f64),
    SelectAudio(Option<TrackId>),
    SelectSubtitle(Option<TrackId>),
    AddSubtitleFile(PathBuf),
    AddAudioFile(PathBuf),
    SetAudioDelay(MediaTime),
    SetSubtitleDelay(MediaTime),
    SetAudioDsp(AudioDsp),
    SetAudioDevice(Option<String>),
    SetDeinterlace(Deinterlace),
    /// A-B repeat; `None` clears.
    SetAbLoop(Option<(MediaTime, MediaTime)>),
    SetPitchCorrection(bool),
    Shutdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct PlaybackStats {
    pub frames_decoded: u64,
    pub frames_presented: u64,
    pub frames_dropped: u64,
    pub audio_underruns: u64,
    pub av_offset_ms: f64,
    pub video_queue: usize,
    pub audio_buffer_ms: f64,
    pub packet_queue_bytes: usize,
    pub input_bitrate: u64,
    pub decode_fps: f64,
}

/// Events the engine emits to the UI.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    StateChanged(PlaybackState),
    MediaOpened(Box<MediaInfo>),
    /// Throttled position updates (~10 Hz) while playing.
    Position {
        position: MediaTime,
        buffered: Option<MediaTime>,
    },
    TracksSelected {
        audio: Option<TrackId>,
        subtitle: Option<TrackId>,
    },
    TracksChanged(Vec<TrackInfo>),
    Buffering(Option<u8>),
    EndOfMedia,
    Error(String),
    Warning(String),
    HardwareDecoding(Option<String>),
    AudioDevices(Vec<String>),
    Stats(PlaybackStats),
    SeekCompleted(MediaTime),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_labels() {
        let t = TrackInfo {
            id: TrackId::Embedded(1),
            kind: TrackKind::Audio,
            codec: "aac".into(),
            codec_long: String::new(),
            language: Some("eng".into()),
            title: Some("Commentary".into()),
            default: true,
            forced: false,
            hearing_impaired: false,
            details: String::new(),
            bit_rate: None,
        };
        assert_eq!(t.label(0), "English — Commentary");
        let t2 = TrackInfo {
            language: None,
            title: None,
            forced: true,
            ..t.clone()
        };
        assert_eq!(t2.label(2), "Track 3 · Forced");
    }

    #[test]
    fn language_preferences() {
        assert!(language_matches("eng", "en"));
        assert!(language_matches("EN", "en"));
        assert!(!language_matches("fre", "en"));
        assert!(!language_matches("xx", "yy"));
        assert!(language_matches("xx", "xx"));
    }

    #[test]
    fn picture_settings_are_sanitized() {
        let p = PictureSettings {
            zoom: f32::NAN,
            rotation: 450,
            contrast: 9.0,
            crop: [0.9, -1.0, 0.1, 0.0],
            ..Default::default()
        }
        .sanitized();
        assert_eq!(p.zoom, 1.0);
        assert_eq!(p.rotation, 90);
        assert_eq!(p.contrast, 2.0);
        assert_eq!(p.crop, [0.45, 0.0, 0.1, 0.0]);
        assert!(PictureSettings::default().color_is_neutral());
    }
}
