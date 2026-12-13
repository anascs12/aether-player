//! Persistent user settings (TOML), with defaults, validation and atomic saves.
//!
//! Every field has a serde default so older/newer config files load cleanly.
//! A file that fails to parse is preserved as `settings.toml.bad` and defaults
//! are used, so a broken config never prevents the player from starting.

use crate::player::{AspectMode, ChannelMode, Deinterlace};
use crate::playlist::RepeatMode;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

/// An sRGB colour with alpha, serialised as `"#RRGGBBAA"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba(pub u32);

impl Rgba {
    pub const WHITE: Self = Self(0xffff_ffff);
    pub const BLACK: Self = Self(0x0000_00ff);
    pub fn r(self) -> u8 {
        (self.0 >> 24) as u8
    }
    pub fn g(self) -> u8 {
        (self.0 >> 16) as u8
    }
    pub fn b(self) -> u8 {
        (self.0 >> 8) as u8
    }
    pub fn a(self) -> u8 {
        self.0 as u8
    }
    pub fn from_rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self(u32::from_be_bytes([r, g, b, a]))
    }
    pub fn to_hex(self) -> String {
        format!("#{:08X}", self.0)
    }
    pub fn parse(s: &str) -> Option<Self> {
        let h = s.trim().strip_prefix('#')?;
        match h.len() {
            6 => u32::from_str_radix(h, 16)
                .ok()
                .map(|v| Self((v << 8) | 0xff)),
            8 => u32::from_str_radix(h, 16).ok().map(Self),
            _ => None,
        }
    }
}

impl Serialize for Rgba {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_hex())
    }
}
impl<'de> Deserialize<'de> for Rgba {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Rgba::parse(&s).ok_or_else(|| {
            serde::de::Error::custom(format!("invalid colour {s:?}, expected #RRGGBB[AA]"))
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Accent {
    #[default]
    Blue,
    Purple,
    Pink,
    Red,
    Orange,
    Yellow,
    Green,
    Graphite,
}

impl Accent {
    pub const ALL: [Accent; 8] = [
        Accent::Blue,
        Accent::Purple,
        Accent::Pink,
        Accent::Red,
        Accent::Orange,
        Accent::Yellow,
        Accent::Green,
        Accent::Graphite,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Toggle3 {
    #[default]
    System,
    On,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum HwDecode {
    #[default]
    Auto,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ReplayGainMode {
    #[default]
    Off,
    Track,
    Album,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ScreenshotFormat {
    #[default]
    Png,
    Jpeg,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct General {
    pub resume_playback: bool,
    pub remember_recent: bool,
    pub max_recent: u32,
    pub auto_next_episode: bool,
    pub pause_when_minimized: bool,
    pub open_folder_recursive: bool,
    /// Publish now-playing state to the OS and accept its media keys
    /// (MPRIS on Linux, Now Playing on macOS).
    pub system_media_controls: bool,
    /// Keep the display awake while a video is playing.
    pub inhibit_screensaver: bool,
    /// Reopen the window at its last size.
    pub remember_window_size: bool,
}
impl Default for General {
    fn default() -> Self {
        Self {
            resume_playback: true,
            remember_recent: true,
            max_recent: 20,
            auto_next_episode: true,
            pause_when_minimized: false,
            open_folder_recursive: true,
            system_media_controls: true,
            inhibit_screensaver: true,
            remember_window_size: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub theme: Theme,
    pub accent: Accent,
    pub reduce_motion: Toggle3,
    pub high_contrast: bool,
    /// Interface scale on top of the OS scale factor.
    pub ui_scale: f32,
    pub show_sidebar: bool,
    /// Hide playback controls after this many ms of inactivity.
    pub controls_autohide_ms: u32,
    pub show_remaining_time: bool,
}
impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            accent: Accent::Blue,
            reduce_motion: Toggle3::System,
            high_contrast: false,
            ui_scale: 1.0,
            show_sidebar: false,
            controls_autohide_ms: 2500,
            show_remaining_time: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Playback {
    pub autoplay: bool,
    pub default_speed: f64,
    pub seek_step_s: u32,
    pub seek_step_large_s: u32,
    pub repeat: RepeatMode,
    pub shuffle: bool,
    pub precise_seek: bool,
    pub pitch_correction: bool,
}
impl Default for Playback {
    fn default() -> Self {
        Self {
            autoplay: true,
            default_speed: 1.0,
            seek_step_s: 5,
            seek_step_large_s: 30,
            repeat: RepeatMode::Off,
            shuffle: false,
            precise_seek: true,
            pitch_correction: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Video {
    pub hardware_decoding: HwDecode,
    pub deinterlace: Deinterlace,
    pub default_aspect: AspectMode,
    pub screenshot_dir: Option<PathBuf>,
    pub screenshot_format: ScreenshotFormat,
    pub always_on_top: bool,
}
impl Default for Video {
    fn default() -> Self {
        Self {
            hardware_decoding: HwDecode::Auto,
            deinterlace: Deinterlace::Auto,
            default_aspect: AspectMode::Auto,
            screenshot_dir: None,
            screenshot_format: ScreenshotFormat::Png,
            always_on_top: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Audio {
    /// 0.0 … 1.5 (values above 1 amplify).
    pub volume: f32,
    pub muted: bool,
    pub device: Option<String>,
    pub normalize: bool,
    pub replaygain: ReplayGainMode,
    pub channel_mode: ChannelMode,
    pub balance: f32,
    pub eq_enabled: bool,
    pub eq_preset: String,
    pub eq_bands: [f32; 10],
    pub eq_preamp: f32,
    pub preferred_languages: Vec<String>,
}
impl Default for Audio {
    fn default() -> Self {
        Self {
            volume: 1.0,
            muted: false,
            device: None,
            normalize: false,
            replaygain: ReplayGainMode::Off,
            channel_mode: ChannelMode::Stereo,
            balance: 0.0,
            eq_enabled: false,
            eq_preset: "Flat".into(),
            eq_bands: [0.0; 10],
            eq_preamp: 0.0,
            preferred_languages: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Subtitles {
    pub auto_load: bool,
    pub enabled_by_default: bool,
    pub preferred_languages: Vec<String>,
    pub font_family: String,
    /// Relative size, 1.0 = default.
    pub font_scale: f32,
    pub text_color: Rgba,
    pub outline_color: Rgba,
    pub outline_width: f32,
    pub background: bool,
    pub background_color: Rgba,
    pub bold: bool,
    /// Vertical position, 0 = bottom … 100 = top.
    pub position: f32,
    /// Apply the style above to ASS/SSA subtitles too.
    pub override_ass: bool,
    /// "auto" or an encoding label such as "windows-1252".
    pub encoding: String,
}
impl Default for Subtitles {
    fn default() -> Self {
        Self {
            auto_load: true,
            enabled_by_default: true,
            preferred_languages: Vec::new(),
            font_family: String::new(),
            font_scale: 1.0,
            text_color: Rgba::WHITE,
            outline_color: Rgba(0x0000_00e6),
            outline_width: 2.0,
            background: false,
            background_color: Rgba(0x0000_0099),
            bold: false,
            position: 0.0,
            override_ass: false,
            encoding: "auto".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Network {
    pub caching_ms: u32,
    pub timeout_s: u32,
    pub reconnect: bool,
    pub user_agent: Option<String>,
}
impl Default for Network {
    fn default() -> Self {
        Self {
            caching_ms: 1500,
            timeout_s: 15,
            reconnect: true,
            user_agent: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Privacy {
    pub keep_history: bool,
    pub save_resume_positions: bool,
}
impl Default for Privacy {
    fn default() -> Self {
        Self {
            keep_history: true,
            save_resume_positions: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Advanced {
    /// trace | debug | info | warn | error
    pub log_level: String,
    pub ffmpeg_log: bool,
    /// 0 = automatic.
    pub decoder_threads: u32,
    pub max_packet_queue_mb: u32,
    pub show_stats_overlay: bool,
}
impl Default for Advanced {
    fn default() -> Self {
        Self {
            log_level: "info".into(),
            ffmpeg_log: false,
            decoder_threads: 0,
            max_packet_queue_mb: 64,
            show_stats_overlay: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Settings {
    pub general: General,
    pub appearance: Appearance,
    pub playback: Playback,
    pub video: Video,
    pub audio: Audio,
    pub subtitles: Subtitles,
    pub network: Network,
    pub privacy: Privacy,
    pub advanced: Advanced,
    /// User overrides: action name → list of chords ("Ctrl+O"). Empty list unbinds.
    pub shortcuts: BTreeMap<String, Vec<String>>,
    /// Last window geometry (logical points); written on exit.
    pub window: WindowState,
}

/// Remembered main-window geometry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WindowState {
    /// Inner size in logical points, if known.
    pub size: Option<[f32; 2]>,
    pub maximized: bool,
}

impl WindowState {
    /// Smallest and largest inner sizes we will restore.
    pub const MIN: [f32; 2] = [480.0, 320.0];
    pub const MAX: [f32; 2] = [16_384.0, 16_384.0];
}

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("could not read settings: {0}")]
    Io(#[from] std::io::Error),
    #[error("could not encode settings: {0}")]
    Encode(#[from] toml::ser::Error),
}

/// Result of loading settings: the values plus any problem worth telling the user.
#[derive(Debug)]
pub struct Loaded {
    pub settings: Settings,
    pub warning: Option<String>,
}

impl Settings {
    /// Clamps every numeric field into its valid range.
    pub fn validate(&mut self) {
        fn fin(v: f32, lo: f32, hi: f32, d: f32) -> f32 {
            if v.is_finite() { v.clamp(lo, hi) } else { d }
        }
        let a = &mut self.appearance;
        a.ui_scale = fin(a.ui_scale, 0.75, 2.0, 1.0);
        a.controls_autohide_ms = a.controls_autohide_ms.clamp(500, 30_000);
        let g = &mut self.general;
        g.max_recent = g.max_recent.clamp(0, 200);
        let p = &mut self.playback;
        p.default_speed = if p.default_speed.is_finite() {
            p.default_speed.clamp(0.25, 4.0)
        } else {
            1.0
        };
        p.seek_step_s = p.seek_step_s.clamp(1, 600);
        p.seek_step_large_s = p.seek_step_large_s.clamp(1, 3600);
        let au = &mut self.audio;
        au.volume = fin(au.volume, 0.0, 1.5, 1.0);
        au.balance = fin(au.balance, -1.0, 1.0, 0.0);
        au.eq_preamp = fin(au.eq_preamp, -12.0, 12.0, 0.0);
        for b in &mut au.eq_bands {
            *b = fin(*b, -12.0, 12.0, 0.0);
        }
        au.preferred_languages.retain(|l| !l.trim().is_empty());
        let s = &mut self.subtitles;
        s.font_scale = fin(s.font_scale, 0.3, 4.0, 1.0);
        s.outline_width = fin(s.outline_width, 0.0, 10.0, 2.0);
        s.position = fin(s.position, 0.0, 100.0, 0.0);
        s.preferred_languages.retain(|l| !l.trim().is_empty());
        let n = &mut self.network;
        n.caching_ms = n.caching_ms.clamp(0, 60_000);
        n.timeout_s = n.timeout_s.clamp(1, 300);
        if let Some(ua) = &n.user_agent
            && (ua.len() > 512 || ua.chars().any(char::is_control))
        {
            n.user_agent = None;
        }
        if let Some([w, h]) = self.window.size {
            let ok = |v: f32, lo: f32, hi: f32| v.is_finite() && (lo..=hi).contains(&v);
            if !(ok(w, WindowState::MIN[0], WindowState::MAX[0])
                && ok(h, WindowState::MIN[1], WindowState::MAX[1]))
            {
                self.window.size = None;
            }
        }
        let ad = &mut self.advanced;
        ad.decoder_threads = ad.decoder_threads.min(64);
        ad.max_packet_queue_mb = ad.max_packet_queue_mb.clamp(4, 2048);
        if !matches!(
            ad.log_level.as_str(),
            "trace" | "debug" | "info" | "warn" | "error"
        ) {
            ad.log_level = "info".into();
        }
    }

    pub fn from_toml(text: &str) -> Result<Self, toml::de::Error> {
        let mut s: Self = toml::from_str(text)?;
        s.validate();
        Ok(s)
    }

    pub fn to_toml(&self) -> Result<String, SettingsError> {
        Ok(toml::to_string_pretty(self)?)
    }

    /// Loads settings; a missing file yields defaults, a corrupt file is moved aside.
    pub fn load(path: &Path) -> Loaded {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Loaded {
                    settings: Self::default(),
                    warning: None,
                };
            }
            Err(e) => {
                return Loaded {
                    settings: Self::default(),
                    warning: Some(format!("Settings could not be read: {e}")),
                };
            }
        };
        match Self::from_toml(&text) {
            Ok(settings) => Loaded {
                settings,
                warning: None,
            },
            Err(e) => {
                let bad = path.with_extension("toml.bad");
                let _ = std::fs::rename(path, &bad);
                Loaded {
                    settings: Self::default(),
                    warning: Some(format!(
                        "Settings were reset because the file could not be parsed ({}). The old file was kept as {}.",
                        e.message(),
                        bad.display()
                    )),
                }
            }
        }
    }

    /// Writes atomically: temp file in the same directory, fsync, rename.
    pub fn save(&self, path: &Path) -> Result<(), SettingsError> {
        let text = self.to_toml()?;
        atomic_write(path, text.as_bytes())?;
        Ok(())
    }
}

/// Writes `data` to `path` atomically (temp file + rename).
pub fn atomic_write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    let tmp = dir.join(format!(".{name}.tmp{}", std::process::id()));
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Named 10-band equaliser presets (dB).
pub const EQ_PRESETS: &[(&str, [f32; 10])] = &[
    ("Flat", [0.0; 10]),
    (
        "Acoustic",
        [4.5, 4.5, 3.5, 1.0, 1.5, 1.5, 3.0, 3.5, 3.0, 1.5],
    ),
    (
        "Bass Booster",
        [5.5, 4.5, 4.0, 2.5, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    ),
    (
        "Bass Reducer",
        [-5.5, -4.5, -4.0, -2.5, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    ),
    (
        "Classical",
        [4.5, 3.5, 3.0, 2.5, -1.5, -1.5, 0.0, 2.0, 3.0, 3.5],
    ),
    ("Dance", [3.5, 6.5, 5.0, 0.0, 2.0, 3.5, 5.0, 4.5, 3.5, 0.0]),
    (
        "Electronic",
        [4.0, 3.5, 1.0, 0.0, -2.0, 2.0, 1.0, 1.5, 4.0, 4.5],
    ),
    (
        "Hip-Hop",
        [5.0, 4.0, 1.5, 3.0, -1.0, -1.0, 1.5, -0.5, 2.0, 3.0],
    ),
    ("Jazz", [4.0, 3.0, 1.5, 2.0, -1.5, -1.5, 0.0, 1.5, 3.0, 3.5]),
    (
        "Loudness",
        [6.0, 4.0, 0.0, 0.0, -2.0, 0.0, -1.0, -5.0, 5.0, 1.0],
    ),
    (
        "Lounge",
        [-3.0, -1.5, -0.5, 1.5, 4.0, 2.5, 0.0, -1.5, 2.0, 1.0],
    ),
    (
        "Pop",
        [-1.5, -1.0, 0.0, 2.0, 4.0, 4.0, 2.0, 0.0, -1.0, -1.5],
    ),
    ("Rock", [5.0, 4.0, 3.0, 1.5, -0.5, -1.0, 0.5, 2.5, 3.5, 4.5]),
    (
        "Spoken Word",
        [-3.5, -0.5, 0.0, 0.5, 3.5, 4.5, 4.5, 4.0, 2.5, 0.0],
    ),
    (
        "Treble Booster",
        [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.5, 4.0, 4.5, 5.5],
    ),
    (
        "Vocal Booster",
        [-1.5, -3.0, -3.0, 1.5, 4.0, 4.0, 3.0, 1.5, 0.0, -1.5],
    ),
];

/// Centre frequencies (Hz) of the 10 equaliser bands.
pub const EQ_FREQUENCIES: [f32; 10] = [
    31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_round_trip() {
        let s = Settings::default();
        let t = s.to_toml().unwrap();
        assert_eq!(Settings::from_toml(&t).unwrap(), s);
    }

    #[test]
    fn partial_and_unknown_fields_load() {
        let s =
            Settings::from_toml("[audio]\nvolume = 0.5\nfuture_option = 1\n[new_section]\nx = 2\n")
                .unwrap();
        assert_eq!(s.audio.volume, 0.5);
        assert_eq!(s.subtitles, Subtitles::default());
    }

    #[test]
    fn values_are_clamped() {
        let s = Settings::from_toml("[audio]\nvolume = 9.0\nbalance = -3\n[playback]\ndefault_speed = 100\n[advanced]\nlog_level = \"loud\"\n")
            .unwrap();
        assert_eq!(s.audio.volume, 1.5);
        assert_eq!(s.audio.balance, -1.0);
        assert_eq!(s.playback.default_speed, 4.0);
        assert_eq!(s.advanced.log_level, "info");
    }

    #[test]
    fn window_size_is_validated() {
        let s =
            Settings::from_toml("[window]\nsize = [1280.0, 720.0]\nmaximized = true\n").unwrap();
        assert_eq!(s.window.size, Some([1280.0, 720.0]));
        assert!(s.window.maximized);
        let s = Settings::from_toml("[window]\nsize = [10.0, 720.0]\n").unwrap();
        assert_eq!(s.window.size, None);
        let s = Settings::from_toml("[window]\nsize = [1e9, 720.0]\n").unwrap();
        assert_eq!(s.window.size, None);
    }

    #[test]
    fn colours_parse() {
        assert_eq!(Rgba::parse("#FF0000"), Some(Rgba(0xff00_00ff)));
        assert_eq!(Rgba::parse("#11223344"), Some(Rgba(0x1122_3344)));
        assert_eq!(Rgba::parse("red"), None);
        assert!(Settings::from_toml("[subtitles]\ntext_color = \"blue\"\n").is_err());
    }

    #[test]
    fn save_and_load_from_disk_and_recover_from_corruption() {
        let dir = std::env::temp_dir().join(format!("aether-settings-test-{}", std::process::id()));
        let path = dir.join("settings.toml");
        let mut s = Settings::default();
        s.audio.volume = 0.25;
        s.shortcuts.insert("toggle_play".into(), vec!["K".into()]);
        s.save(&path).unwrap();
        let l = Settings::load(&path);
        assert!(l.warning.is_none());
        assert_eq!(l.settings, s);
        std::fs::write(&path, "this is = = not toml").unwrap();
        let l = Settings::load(&path);
        assert!(l.warning.is_some());
        assert_eq!(l.settings, Settings::default());
        assert!(path.with_extension("toml.bad").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn eq_presets_are_in_range() {
        for (name, bands) in EQ_PRESETS {
            assert!(bands.iter().all(|b| (-12.0..=12.0).contains(b)), "{name}");
        }
    }
}
