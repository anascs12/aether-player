//! Application state and behaviour: mirrors the engine's state from its
//! events, turns user actions into engine commands, and owns the
//! playlist, library, settings and background jobs (file dialogs, folder
//! scans, screenshots).

use crate::keys;
use crate::platform::{self, NowPlaying, Remote};
use crate::theme;
use aether_core::episode::find_next_episode;
use aether_core::keymap::{Action, Chord, KeyMap};
use aether_core::media::{FileClass, classify};
use aether_core::player::{
    AudioDsp, Chapter, Command, Event, MediaInfo, PictureSettings, PlaybackStats, SeekMode,
    TrackId, TrackInfo, TrackKind,
};
use aether_core::playlist::{Playlist, RepeatMode, parse_playlist_file, scan_folder, write_m3u8};
use aether_core::settings::{ScreenshotFormat, Settings, atomic_write};
use aether_core::{APP_NAME, MediaSource, MediaTime, PlaybackState};
use aether_engine::{Engine, EngineConfig, ImageFormat, Presenter, VideoFrame};
use aether_library::{FileFact, Library, Query};
use eframe::egui;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::{Duration, Instant};

/// Speeds offered by the speed menu and stepped through by shortcuts.
pub const SPEEDS: [f64; 15] = [
    0.25, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0,
];
const RESUME_MIN: MediaTime = MediaTime::from_millis(10_000);
const RESUME_SAVE_INTERVAL: Duration = Duration::from_secs(10);
const MAX_FOLDER_ITEMS: usize = 10_000;
/// Media-control requests handled per frame (the queue itself is bounded).
const REMOTE_PER_FRAME: usize = 16;

/// Where the application keeps its files.
#[derive(Debug, Clone)]
pub struct Paths {
    pub settings: PathBuf,
    pub library: PathBuf,
    /// Used when no screenshot folder is configured.
    pub screenshots: PathBuf,
}

/// Everything `run` needs to start the UI.
#[derive(Debug)]
pub struct LaunchOptions {
    pub paths: Paths,
    pub settings: Settings,
    /// Problem found while loading settings (shown once).
    pub settings_warning: Option<String>,
    /// Files or URLs given on the command line.
    pub open: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastAction {
    StartOver,
    OpenScreenshotFolder,
}

#[derive(Debug, Clone)]
pub struct Toast {
    pub id: u64,
    pub kind: ToastKind,
    pub text: String,
    pub until: Instant,
    pub action: Option<(String, ToastAction)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarTab {
    Playlist,
    Library,
    Recent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrefsSection {
    General,
    Appearance,
    Playback,
    Video,
    Audio,
    Subtitles,
    Network,
    Privacy,
    Shortcuts,
    Advanced,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectsTab {
    Equalizer,
    Audio,
    Picture,
    Sync,
}

/// What a file dialog was opened for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogPurpose {
    OpenFiles,
    OpenFolder,
    AddToPlaylist,
    Subtitle,
    ExternalAudio,
    LibraryFolder,
    ScreenshotFolder,
    SavePlaylist,
}

/// Engine state as last reported.
#[derive(Debug)]
pub struct Mirror {
    pub state: PlaybackState,
    pub source: Option<MediaSource>,
    pub info: Option<MediaInfo>,
    pub tracks: Vec<TrackInfo>,
    pub position: MediaTime,
    pub buffered: Option<MediaTime>,
    pub buffering: Option<u8>,
    pub audio: Option<TrackId>,
    pub subtitle: Option<TrackId>,
    pub volume: f32,
    pub muted: bool,
    pub speed: f64,
    pub audio_delay: MediaTime,
    pub subtitle_delay: MediaTime,
    pub ab: (Option<MediaTime>, Option<MediaTime>),
    pub hw: Option<String>,
    pub stats: Option<PlaybackStats>,
    pub devices: Vec<String>,
    /// Resume position applied at the last open.
    pub resumed_from: Option<MediaTime>,
    pub last_resume_save: Instant,
    /// Consecutive items that failed to open (stops runaway skipping).
    pub failures: usize,
}

/// Transient interface state.
pub struct UiState {
    pub show_sidebar: bool,
    pub sidebar_tab: SidebarTab,
    pub prefs_open: bool,
    pub prefs_section: PrefsSection,
    pub effects_open: bool,
    pub effects_tab: EffectsTab,
    pub info_open: bool,
    pub about_open: bool,
    pub url_open: bool,
    pub url_text: String,
    pub url_error: Option<String>,
    pub goto_open: bool,
    pub goto_text: String,
    pub goto_error: bool,
    pub show_stats: bool,
    pub toasts: VecDeque<Toast>,
    pub next_toast: u64,
    pub osd: Option<(String, Instant)>,
    pub last_activity: Instant,
    pub pointer_over_hud: bool,
    /// Top edge of the floating controls last frame (screen points), used to
    /// lift subtitles clear of them.
    pub hud_top: Option<f32>,
    /// Position shown while dragging the seek bar.
    pub scrub: Option<MediaTime>,
    pub last_scrub_seek: Option<Instant>,
    pub fullscreen: bool,
    pub on_top: bool,
    /// Shortcut editor: the action waiting for a key press.
    pub recording: Option<Action>,
    pub library_query: String,
    pub library_kind: Option<aether_library::Kind>,
    pub library_sort: aether_library::Sort,
    pub library_cache: Option<Vec<aether_library::Entry>>,
    pub recent_cache: Option<Vec<aether_library::Entry>>,
    pub folders_cache: Option<Vec<aether_library::Folder>>,
    pub scanning: usize,
    pub dialog_busy: bool,
    pub minimized_paused: bool,
    pub playlist_selected: Option<usize>,
    pub confirm_clear_history: bool,
    pub subtitle_tex: Option<(u64, egui::TextureHandle)>,
}

enum Job {
    Dialog(DialogPurpose, Vec<PathBuf>),
    Scan(i64, Result<Vec<FileFact>, String>),
    Screenshot(Result<PathBuf, String>),
}

pub struct App {
    pub settings: Settings,
    pub paths: Paths,
    pub keymap: KeyMap,
    pub engine: Engine,
    pub presenter: Arc<Presenter>,
    pub library: Option<Library>,
    pub playlist: Playlist,
    pub p: Mirror,
    pub picture: PictureSettings,
    pub ui: UiState,
    pub ctx: egui::Context,
    settings_dirty: Option<Instant>,
    jobs_tx: SyncSender<Job>,
    jobs_rx: Receiver<Job>,
    applied_appearance: Option<aether_core::settings::Appearance>,
    /// OS media controls and screensaver inhibition.
    system: platform::System,
    /// Incremented for every opened item (MPRIS track ids).
    track_serial: u64,
}

impl std::fmt::Debug for App {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("App")
    }
}

impl App {
    pub fn new(ctx: egui::Context, opts: LaunchOptions) -> Result<Self, String> {
        let LaunchOptions {
            paths,
            settings,
            settings_warning,
            open,
        } = opts;
        let waker_ctx = ctx.clone();
        let ctx_for_system = ctx.clone();
        let engine = Engine::new(
            EngineConfig::from_settings(&settings),
            Arc::new(move || waker_ctx.request_repaint()),
        )
        .map_err(|e| format!("cannot start the playback engine: {e}"))?;
        let presenter = Arc::clone(engine.presenter());
        let (keymap, bad) = KeyMap::with_overrides(&settings.shortcuts);
        let library = match Library::open(&paths.library) {
            Ok(l) => Some(l),
            Err(e) => {
                tracing::error!("media library unavailable: {e}");
                None
            }
        };
        let mut playlist = Playlist::new();
        playlist.repeat = settings.playback.repeat;
        playlist.set_shuffle(settings.playback.shuffle);
        let (jobs_tx, jobs_rx) = sync_channel(32);
        let now = Instant::now();
        let mut app = Self {
            p: Mirror {
                state: PlaybackState::Idle,
                source: None,
                info: None,
                tracks: Vec::new(),
                position: MediaTime::ZERO,
                buffered: None,
                buffering: None,
                audio: None,
                subtitle: None,
                volume: settings.audio.volume,
                muted: settings.audio.muted,
                speed: 1.0,
                audio_delay: MediaTime::ZERO,
                subtitle_delay: MediaTime::ZERO,
                ab: (None, None),
                hw: None,
                stats: None,
                devices: Vec::new(),
                resumed_from: None,
                last_resume_save: now,
                failures: 0,
            },
            picture: PictureSettings {
                aspect: settings.video.default_aspect,
                ..Default::default()
            },
            ui: UiState {
                show_sidebar: settings.appearance.show_sidebar,
                sidebar_tab: SidebarTab::Playlist,
                prefs_open: false,
                prefs_section: PrefsSection::General,
                effects_open: false,
                effects_tab: EffectsTab::Equalizer,
                info_open: false,
                about_open: false,
                url_open: false,
                url_text: String::new(),
                url_error: None,
                goto_open: false,
                goto_text: String::new(),
                goto_error: false,
                show_stats: settings.advanced.show_stats_overlay,
                toasts: VecDeque::new(),
                next_toast: 0,
                osd: None,
                last_activity: now,
                pointer_over_hud: false,
                hud_top: None,
                scrub: None,
                last_scrub_seek: None,
                fullscreen: false,
                on_top: false,
                recording: None,
                library_query: String::new(),
                library_kind: None,
                library_sort: aether_library::Sort::Title,
                library_cache: None,
                recent_cache: None,
                folders_cache: None,
                scanning: 0,
                dialog_busy: false,
                minimized_paused: false,
                playlist_selected: None,
                confirm_clear_history: false,
                subtitle_tex: None,
            },
            settings,
            paths,
            keymap,
            engine,
            presenter,
            library,
            playlist,
            ctx,
            settings_dirty: None,
            jobs_tx,
            jobs_rx,
            applied_appearance: None,
            system: platform::System::new(ctx_for_system),
            track_serial: 0,
        };
        app.system
            .set_media_controls(app.settings.general.system_media_controls);
        if app.settings.playback.default_speed != 1.0 {
            app.set_speed(app.settings.playback.default_speed);
        }
        if let Some(w) = settings_warning {
            app.toast(ToastKind::Warning, w);
        }
        if !bad.is_empty() {
            app.toast(
                ToastKind::Warning,
                format!("Ignored invalid shortcuts: {}", bad.join(", ")),
            );
        }
        if app.library.is_none() {
            app.toast(
                ToastKind::Warning,
                "The media library could not be opened; history is disabled.".into(),
            );
        }
        if app.settings.video.always_on_top {
            app.set_on_top(true);
        }
        let open: Vec<PathOrUrl> = open
            .iter()
            .filter_map(|s| PathOrUrl::parse(s, &mut app))
            .collect();
        if !open.is_empty() {
            app.open_many(open, true);
        }
        Ok(app)
    }

    // -- per-frame housekeeping --------------------------------------------

    /// Applies appearance changes, drains engine events and background jobs.
    pub fn update(&mut self) {
        if self.applied_appearance.as_ref() != Some(&self.settings.appearance) {
            theme::apply(&self.ctx, &self.settings.appearance);
            self.applied_appearance = Some(self.settings.appearance.clone());
        }
        for _ in 0..256 {
            let Some(ev) = self.engine.poll_event() else {
                break;
            };
            self.on_event(ev);
        }
        // Jobs are bounded by the channel's capacity, so this drains a finite set.
        while let Ok(job) = self.jobs_rx.try_recv() {
            self.on_job(job);
        }
        let now = Instant::now();
        if self.p.state == PlaybackState::Playing
            && now - self.p.last_resume_save >= RESUME_SAVE_INTERVAL
        {
            self.save_resume();
        }
        if let Some(t) = self.settings_dirty
            && now - t >= Duration::from_millis(600)
        {
            self.save_settings();
        }
        self.ui.toasts.retain(|t| t.until > now);
        if self.ui.osd.as_ref().is_some_and(|(_, until)| *until <= now) {
            self.ui.osd = None;
        }
        self.handle_minimize();
        self.sync_system();
        self.remember_window();
    }

    // -- desktop integration -------------------------------------------------

    /// Exchanges state with the OS: media-control requests in, now-playing
    /// state and screensaver inhibition out.
    fn sync_system(&mut self) {
        for _ in 0..REMOTE_PER_FRAME {
            let Some(r) = self.system.poll() else { break };
            self.on_remote(r);
        }
        let np = self.now_playing();
        self.system.publish(&np);
        let video = self.p.info.as_ref().is_some_and(|i| !i.is_audio_only());
        self.system.set_inhibit(
            self.settings.general.inhibit_screensaver
                && self.p.state == PlaybackState::Playing
                && video,
        );
    }

    fn now_playing(&self) -> NowPlaying {
        let status = match self.p.state {
            PlaybackState::Playing => platform::Status::Playing,
            PlaybackState::Paused | PlaybackState::Opening => platform::Status::Paused,
            _ => platform::Status::Stopped,
        };
        let (title, artist, album) = match &self.p.info {
            Some(i) => (
                Some(
                    i.tag("title")
                        .map(str::trim)
                        .filter(|t| !t.is_empty())
                        .map_or_else(|| media_title(i, self.p.source.as_ref()), str::to_owned),
                ),
                i.tag("artist").map(str::to_owned),
                i.tag("album").map(str::to_owned),
            ),
            None => (
                self.p.source.as_ref().map(MediaSource::display_name),
                None,
                None,
            ),
        };
        let has_item = self.p.source.is_some() && status != platform::Status::Stopped;
        NowPlaying {
            status,
            track: self.track_serial,
            title: title.filter(|_| has_item),
            artist: artist.filter(|_| has_item),
            album: album.filter(|_| has_item),
            url: self
                .p
                .source
                .as_ref()
                .filter(|_| has_item)
                .map(MediaSource::to_uri),
            length_us: self.duration().filter(|_| has_item).map(|d| d.as_micros()),
            position_us: if has_item {
                self.p.position.as_micros()
            } else {
                0
            },
            rate: self.p.speed,
            volume: if self.p.muted {
                0.0
            } else {
                f64::from(self.p.volume)
            },
            can_next: self.playlist.peek_next(false).is_some(),
            can_previous: has_item || self.playlist.current_index().is_some_and(|i| i > 0),
            can_seek: has_item && self.seekable(),
        }
    }

    fn on_remote(&mut self, r: Remote) {
        tracing::debug!("media control: {r:?}");
        match r {
            Remote::Play => match self.p.state {
                PlaybackState::Paused | PlaybackState::Ended => self.engine.send(Command::Play),
                PlaybackState::Stopped | PlaybackState::Idle | PlaybackState::Error
                    if !self.playlist.is_empty() =>
                {
                    self.toggle_play();
                }
                _ => {}
            },
            Remote::Pause => {
                if self.p.state == PlaybackState::Playing {
                    self.engine.send(Command::Pause);
                }
            }
            Remote::Toggle => {
                if self.has_media() || !self.playlist.is_empty() {
                    self.toggle_play();
                }
            }
            Remote::Stop => self.stop(),
            Remote::Next => self.next_item(),
            Remote::Previous => self.previous_item(),
            Remote::SeekBy(us) => {
                let t = self.p.position + MediaTime::from_micros(us);
                self.seek_to(t, self.seek_mode());
            }
            Remote::SetPosition(us) => self.seek_to(MediaTime::from_micros(us), self.seek_mode()),
            Remote::Volume(v) => self.set_volume(v as f32),
            Remote::Rate(r) => self.set_speed(r),
            Remote::OpenUri(u) => {
                if let Some(item) = PathOrUrl::parse(&u, self) {
                    self.open_many(vec![item], true);
                }
            }
            Remote::Raise => {
                self.ctx
                    .send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            Remote::Quit => self.ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        }
    }

    /// Tracks the window geometry so it can be restored next launch.
    fn remember_window(&mut self) {
        let (inner, maximized, fullscreen) = self.ctx.input(|i| {
            let v = i.viewport();
            (v.inner_rect, v.maximized, v.fullscreen)
        });
        if fullscreen == Some(true) || self.ui.fullscreen {
            return;
        }
        let w = &mut self.settings.window;
        w.maximized = maximized.unwrap_or(false);
        if !w.maximized
            && let Some(r) = inner
        {
            w.size = Some([r.width().round(), r.height().round()]);
        }
    }

    /// The earliest moment something time-based changes on screen.
    pub fn next_deadline(&self) -> Option<Instant> {
        let mut d: Option<Instant> = None;
        let mut take = |t: Instant| d = Some(d.map_or(t, |x| x.min(t)));
        for t in &self.ui.toasts {
            take(t.until);
        }
        if let Some((_, t)) = &self.ui.osd {
            take(*t);
        }
        if let Some(t) = self.settings_dirty {
            take(t + Duration::from_millis(650));
        }
        if self.p.state == PlaybackState::Playing {
            take(self.ui.last_activity + self.autohide());
        }
        d
    }

    pub fn autohide(&self) -> Duration {
        Duration::from_millis(u64::from(
            self.settings.appearance.controls_autohide_ms.max(500),
        ))
    }

    fn handle_minimize(&mut self) {
        if !self.settings.general.pause_when_minimized {
            return;
        }
        let minimized = self.ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        if minimized && self.p.state == PlaybackState::Playing && !self.ui.minimized_paused {
            self.engine.send(Command::Pause);
            self.ui.minimized_paused = true;
        } else if !minimized && self.ui.minimized_paused {
            self.ui.minimized_paused = false;
            if self.p.state == PlaybackState::Paused {
                self.engine.send(Command::Play);
            }
        }
    }

    pub fn mark_settings_dirty(&mut self) {
        self.settings_dirty = Some(Instant::now());
        self.ctx.request_repaint_after(Duration::from_millis(650));
    }

    /// Pushes the current settings to the engine and schedules a save.
    pub fn settings_changed(&mut self) {
        self.settings.validate();
        self.system
            .set_media_controls(self.settings.general.system_media_controls);
        let mut cfg = EngineConfig::from_settings(&self.settings);
        cfg.volume = self.p.volume;
        cfg.muted = self.p.muted;
        self.engine.set_config(cfg);
        self.playlist.repeat = self.settings.playback.repeat;
        if self.playlist.shuffle() != self.settings.playback.shuffle {
            self.playlist.set_shuffle(self.settings.playback.shuffle);
        }
        self.mark_settings_dirty();
    }

    pub fn save_settings(&mut self) {
        self.settings_dirty = None;
        self.settings.audio.volume = self.p.volume;
        self.settings.audio.muted = self.p.muted;
        self.settings.appearance.show_sidebar = self.ui.show_sidebar;
        self.settings.shortcuts = self.keymap.to_overrides();
        if let Err(e) = self.settings.save(&self.paths.settings) {
            tracing::error!("saving settings failed: {e}");
            self.toast(
                ToastKind::Error,
                format!("Settings could not be saved: {e}"),
            );
        }
    }

    /// Called when the window closes.
    pub fn shutdown(&mut self) {
        self.save_resume();
        self.save_settings();
        self.engine.send(Command::Stop);
        self.system.set_inhibit(false);
        self.system.set_media_controls(false);
    }

    // -- notifications ------------------------------------------------------

    pub fn toast(&mut self, kind: ToastKind, text: String) {
        self.toast_with(kind, text, None);
    }

    pub fn toast_with(
        &mut self,
        kind: ToastKind,
        text: String,
        action: Option<(String, ToastAction)>,
    ) {
        let ttl = match kind {
            ToastKind::Info => 4,
            ToastKind::Warning => 7,
            ToastKind::Error => 10,
        };
        // Collapse repeats of the same message.
        self.ui.toasts.retain(|t| t.text != text);
        self.ui.next_toast += 1;
        self.ui.toasts.push_back(Toast {
            id: self.ui.next_toast,
            kind,
            text,
            until: Instant::now() + Duration::from_secs(ttl),
            action,
        });
        while self.ui.toasts.len() > 4 {
            self.ui.toasts.pop_front();
        }
        self.ctx.request_repaint();
    }

    /// Short on-screen message over the video.
    pub fn osd(&mut self, text: impl Into<String>) {
        self.ui.osd = Some((text.into(), Instant::now() + Duration::from_millis(1400)));
        self.ctx.request_repaint();
    }

    pub fn run_toast_action(&mut self, a: ToastAction) {
        match a {
            ToastAction::StartOver => {
                self.seek_to(MediaTime::ZERO, SeekMode::Exact);
                if let Some(src) = self.p.source.clone() {
                    self.library_do(|l| l.set_resume(&src, None));
                }
            }
            ToastAction::OpenScreenshotFolder => {
                let dir = self.screenshot_dir();
                self.ctx
                    .open_url(egui::OpenUrl::new_tab(format!("file://{}", dir.display())));
            }
        }
    }

    // -- engine events --------------------------------------------------------

    fn on_event(&mut self, ev: Event) {
        match ev {
            Event::StateChanged(s) => {
                let prev = self.p.state;
                self.p.state = s;
                if s == PlaybackState::Error && prev == PlaybackState::Opening {
                    self.on_open_failed();
                }
                if matches!(s, PlaybackState::Stopped | PlaybackState::Idle) {
                    self.p.info = None;
                    self.p.tracks.clear();
                    self.p.buffering = None;
                    self.update_title();
                }
            }
            Event::MediaOpened(info) => self.on_opened(*info),
            Event::Position { position, buffered } => {
                self.p.position = position;
                self.p.buffered = buffered;
            }
            Event::TracksSelected { audio, subtitle } => {
                self.p.audio = audio;
                self.p.subtitle = subtitle;
            }
            Event::TracksChanged(t) => {
                self.p.tracks = t.clone();
                if let Some(i) = &mut self.p.info {
                    i.tracks = t;
                }
            }
            Event::Buffering(b) => self.p.buffering = b,
            Event::EndOfMedia => self.on_end(),
            Event::Error(e) => self.toast(ToastKind::Error, e),
            Event::Warning(w) => self.toast(ToastKind::Warning, w),
            Event::HardwareDecoding(h) => self.p.hw = h,
            Event::AudioDevices(d) => self.p.devices = d,
            Event::Stats(s) => self.p.stats = Some(s),
            Event::SeekCompleted(t) => self.p.position = t,
        }
    }

    fn on_opened(&mut self, info: MediaInfo) {
        self.p.failures = 0;
        self.track_serial += 1;
        self.p.tracks = info.tracks.clone();
        self.p.audio_delay = MediaTime::ZERO;
        self.p.subtitle_delay = MediaTime::ZERO;
        self.p.ab = (None, None);
        self.p.stats = None;
        let title = media_title(&info, self.p.source.as_ref());
        if let Some(src) = self.p.source.clone() {
            if let Some(i) = self.playlist.current_index()
                && let Some(item) = self.playlist.get_mut(i)
                && item.source == src
            {
                item.title = Some(title.clone());
                item.duration = info.duration;
            }
            if self.settings.privacy.keep_history {
                self.library_do(|l| l.record_play(&src, &title, info.duration));
                self.ui.recent_cache = None;
            }
        }
        if let Some(t) = self.p.resumed_from.take() {
            self.toast_with(
                ToastKind::Info,
                format!("Resumed at {}", t.clock()),
                Some(("Start Over".into(), ToastAction::StartOver)),
            );
        }
        self.p.info = Some(info);
        self.p.last_resume_save = Instant::now();
        self.update_title();
    }

    fn on_open_failed(&mut self) {
        self.p.failures += 1;
        if self.p.failures < self.playlist.len()
            && let Some(i) = self.playlist.next(true)
        {
            self.play_index(i);
        }
    }

    fn on_end(&mut self) {
        if let Some(src) = self.p.source.clone() {
            self.library_do(|l| l.set_resume(&src, None));
        }
        if let Some(i) = self.playlist.next(true) {
            self.play_index(i);
            return;
        }
        if self.settings.general.auto_next_episode
            && self.playlist.repeat == RepeatMode::Off
            && let Some(path) = self
                .p
                .source
                .as_ref()
                .and_then(|s| s.as_path())
                .map(Path::to_path_buf)
            && let Some(dir) = path.parent()
            && let Ok(siblings) = scan_folder(dir, false, MAX_FOLDER_ITEMS)
            && let Some(next) = find_next_episode(&path, &siblings)
        {
            let i = self.playlist.push(MediaSource::File(next.clone()));
            self.osd(format!("Next: {}", MediaSource::File(next).display_name()));
            self.play_index(i);
        }
    }

    fn on_job(&mut self, job: Job) {
        match job {
            Job::Dialog(purpose, paths) => {
                self.ui.dialog_busy = false;
                if !paths.is_empty() {
                    self.on_dialog(purpose, paths);
                }
            }
            Job::Scan(folder, res) => {
                self.ui.scanning = self.ui.scanning.saturating_sub(1);
                match res {
                    Ok(files) => {
                        let r = self.library.as_ref().map(|l| l.index_files(folder, &files));
                        match r {
                            Some(Ok(r)) => {
                                let mut msg = format!(
                                    "Library updated: {} added, {} removed",
                                    r.added, r.removed
                                );
                                if r.truncated {
                                    msg.push_str(" (folder too large; indexing stopped early)");
                                }
                                self.toast(ToastKind::Info, msg);
                            }
                            Some(Err(e)) => {
                                self.toast(ToastKind::Error, format!("Library update failed: {e}"))
                            }
                            None => {}
                        }
                        self.invalidate_library();
                    }
                    Err(e) => self.toast(ToastKind::Error, format!("Cannot scan folder: {e}")),
                }
            }
            Job::Screenshot(Ok(p)) => self.toast_with(
                ToastKind::Info,
                format!(
                    "Screenshot saved: {}",
                    p.file_name()
                        .map(|n| n.to_string_lossy())
                        .unwrap_or_default()
                ),
                Some(("Show Folder".into(), ToastAction::OpenScreenshotFolder)),
            ),
            Job::Screenshot(Err(e)) => {
                self.toast(ToastKind::Error, format!("Screenshot failed: {e}"))
            }
        }
    }

    fn on_dialog(&mut self, purpose: DialogPurpose, paths: Vec<PathBuf>) {
        match purpose {
            DialogPurpose::OpenFiles | DialogPurpose::OpenFolder => {
                self.open_many(paths.into_iter().map(PathOrUrl::Path).collect(), true)
            }
            DialogPurpose::AddToPlaylist => {
                self.open_many(paths.into_iter().map(PathOrUrl::Path).collect(), false)
            }
            DialogPurpose::Subtitle => {
                for p in paths {
                    self.engine.send(Command::AddSubtitleFile(p));
                }
            }
            DialogPurpose::ExternalAudio => {
                if let Some(p) = paths.into_iter().next() {
                    self.engine.send(Command::AddAudioFile(p));
                }
            }
            DialogPurpose::LibraryFolder => {
                for p in paths {
                    let id = self.library.as_ref().map(|l| l.add_folder(&p));
                    match id {
                        Some(Ok(id)) => self.scan_library_folder(id),
                        Some(Err(e)) => {
                            self.toast(ToastKind::Error, format!("Cannot add folder: {e}"))
                        }
                        None => {}
                    }
                }
                self.invalidate_library();
            }
            DialogPurpose::ScreenshotFolder => {
                self.settings.video.screenshot_dir = paths.into_iter().next();
                self.settings_changed();
            }
            DialogPurpose::SavePlaylist => {
                if let Some(p) = paths.into_iter().next() {
                    let text = write_m3u8(self.playlist.items());
                    match atomic_write(&p, text.as_bytes()) {
                        Ok(()) => self.toast(ToastKind::Info, "Playlist saved".into()),
                        Err(e) => {
                            self.toast(ToastKind::Error, format!("Cannot save playlist: {e}"))
                        }
                    }
                }
            }
        }
    }

    // -- background jobs ------------------------------------------------------

    /// Shows a native file dialog without blocking rendering (dialogs run
    /// on a worker thread, except on macOS where AppKit requires the main
    /// thread).
    pub fn file_dialog(&mut self, purpose: DialogPurpose) {
        if self.ui.dialog_busy {
            return;
        }
        self.ui.dialog_busy = true;
        let start_dir = self
            .p
            .source
            .as_ref()
            .and_then(|s| s.as_path())
            .and_then(Path::parent)
            .map(Path::to_path_buf);
        let tx = self.jobs_tx.clone();
        let ctx = self.ctx.clone();
        let job = move || {
            let mut d = rfd::FileDialog::new();
            if let Some(dir) = &start_dir {
                d = d.set_directory(dir);
            }
            let media: Vec<&str> = aether_core::media::VIDEO_EXTENSIONS
                .iter()
                .chain(aether_core::media::AUDIO_EXTENSIONS)
                .chain(aether_core::media::PLAYLIST_EXTENSIONS)
                .copied()
                .collect();
            let res: Vec<PathBuf> = match purpose {
                DialogPurpose::OpenFiles | DialogPurpose::AddToPlaylist => d
                    .set_title("Open Media")
                    .add_filter("Media", &media)
                    .add_filter("All files", &["*"])
                    .pick_files()
                    .unwrap_or_default(),
                DialogPurpose::OpenFolder => d
                    .set_title("Open Folder")
                    .pick_folder()
                    .into_iter()
                    .collect(),
                DialogPurpose::LibraryFolder => d
                    .set_title("Add Folder to Library")
                    .pick_folders()
                    .unwrap_or_default(),
                DialogPurpose::ScreenshotFolder => d
                    .set_title("Screenshot Folder")
                    .pick_folder()
                    .into_iter()
                    .collect(),
                DialogPurpose::Subtitle => d
                    .set_title("Add Subtitle File")
                    .add_filter("Subtitles", aether_core::media::SUBTITLE_EXTENSIONS)
                    .add_filter("All files", &["*"])
                    .pick_files()
                    .unwrap_or_default(),
                DialogPurpose::ExternalAudio => d
                    .set_title("Add Audio Track")
                    .add_filter("Audio", aether_core::media::AUDIO_EXTENSIONS)
                    .add_filter("All files", &["*"])
                    .pick_file()
                    .into_iter()
                    .collect(),
                DialogPurpose::SavePlaylist => d
                    .set_title("Save Playlist")
                    .set_file_name("Playlist.m3u8")
                    .add_filter("M3U8 playlist", &["m3u8"])
                    .save_file()
                    .into_iter()
                    .collect(),
            };
            let _ = tx.try_send(Job::Dialog(purpose, res));
            ctx.request_repaint();
        };
        if cfg!(target_os = "macos") {
            job();
        } else if std::thread::Builder::new()
            .name("aether-dialog".into())
            .spawn(job)
            .is_err()
        {
            self.ui.dialog_busy = false;
            self.toast(ToastKind::Error, "Cannot show the file dialog".into());
        }
    }

    pub fn scan_library_folder(&mut self, id: i64) {
        let Some(path) = self.library.as_ref().and_then(|l| l.folder_path(id).ok()) else {
            return;
        };
        let tx = self.jobs_tx.clone();
        let ctx = self.ctx.clone();
        self.ui.scanning += 1;
        let spawned = std::thread::Builder::new()
            .name("aether-scan".into())
            .spawn(move || {
                let r = aether_library::list_folder(&path).map_err(|e| e.to_string());
                // Blocking send: the UI drains the queue every frame.
                let _ = tx.send(Job::Scan(id, r));
                ctx.request_repaint();
            });
        if spawned.is_err() {
            self.ui.scanning -= 1;
        }
    }

    pub fn rescan_library(&mut self) {
        let ids: Vec<i64> = self
            .library
            .as_ref()
            .and_then(|l| l.folders().ok())
            .unwrap_or_default()
            .iter()
            .map(|f| f.id)
            .collect();
        for id in ids {
            self.scan_library_folder(id);
        }
    }

    pub fn invalidate_library(&mut self) {
        self.ui.library_cache = None;
        self.ui.folders_cache = None;
        self.ui.recent_cache = None;
    }

    pub fn library_entries(&mut self) -> &[aether_library::Entry] {
        if self.ui.library_cache.is_none() {
            let q = Query {
                search: self.ui.library_query.clone(),
                kind: self.ui.library_kind,
                folder: None,
                sort: self.ui.library_sort,
                limit: Some(5000),
            };
            self.ui.library_cache = Some(
                self.library
                    .as_ref()
                    .and_then(|l| l.query(&q).ok())
                    .unwrap_or_default(),
            );
        }
        self.ui.library_cache.as_deref().unwrap_or_default()
    }

    pub fn recent_entries(&mut self) -> &[aether_library::Entry] {
        if self.ui.recent_cache.is_none() {
            let n = if self.settings.general.remember_recent {
                self.settings.general.max_recent
            } else {
                0
            };
            self.ui.recent_cache = Some(
                self.library
                    .as_ref()
                    .and_then(|l| l.recent(n).ok())
                    .unwrap_or_default(),
            );
        }
        self.ui.recent_cache.as_deref().unwrap_or_default()
    }

    pub fn library_folders(&mut self) -> &[aether_library::Folder] {
        if self.ui.folders_cache.is_none() {
            self.ui.folders_cache = Some(
                self.library
                    .as_ref()
                    .and_then(|l| l.folders().ok())
                    .unwrap_or_default(),
            );
        }
        self.ui.folders_cache.as_deref().unwrap_or_default()
    }

    /// Runs a library operation, reporting failures as a toast.
    pub fn library_do(&mut self, f: impl FnOnce(&Library) -> aether_library::Result<()>) {
        if let Some(l) = &self.library
            && let Err(e) = f(l)
        {
            tracing::warn!("library: {e}");
        }
    }

    // -- opening ------------------------------------------------------------

    /// Opens files, folders, playlists and URLs. `replace` starts a new
    /// playlist and plays it; otherwise the items are appended.
    pub fn open_many(&mut self, items: Vec<PathOrUrl>, replace: bool) {
        let mut sources = Vec::new();
        for it in items {
            match it {
                PathOrUrl::Url(s) => sources.push((s, None)),
                PathOrUrl::Path(p) => {
                    if p.is_dir() {
                        match scan_folder(
                            &p,
                            self.settings.general.open_folder_recursive,
                            MAX_FOLDER_ITEMS,
                        ) {
                            Ok(files) if files.is_empty() => self.toast(
                                ToastKind::Warning,
                                format!("No playable files in {}", p.display()),
                            ),
                            Ok(files) => sources
                                .extend(files.into_iter().map(|f| (MediaSource::File(f), None))),
                            Err(e) => {
                                self.toast(ToastKind::Error, format!("Cannot open folder: {e}"))
                            }
                        }
                        continue;
                    }
                    match classify(&p) {
                        FileClass::Playlist => match parse_playlist_file(&p) {
                            Ok(entries) if !entries.is_empty() => {
                                sources.extend(entries.into_iter().map(|e| (e.source, e.title)))
                            }
                            // An HLS media playlist is a stream, not a list of items.
                            Ok(_) => sources.push((MediaSource::File(p), None)),
                            Err(e) => {
                                self.toast(ToastKind::Error, format!("Cannot read playlist: {e}"))
                            }
                        },
                        FileClass::Subtitle if self.p.state.is_loaded() => {
                            self.engine.send(Command::AddSubtitleFile(p));
                        }
                        _ => sources.push((MediaSource::File(p), None)),
                    }
                }
            }
        }
        if sources.is_empty() {
            return;
        }
        if replace {
            self.save_resume();
            self.playlist.clear();
        }
        let was_empty = self.playlist.current_index().is_none();
        let mut first = None;
        for (s, title) in sources {
            let i = self.playlist.push_item(s, title, None);
            first.get_or_insert(i);
        }
        if replace || was_empty || !self.p.state.is_loaded() {
            if let Some(i) = first {
                self.play_index(i);
            }
        } else {
            self.ui.show_sidebar = true;
            self.ui.sidebar_tab = SidebarTab::Playlist;
        }
    }

    pub fn open_source(&mut self, src: MediaSource) {
        self.open_many(vec![PathOrUrl::Url(src)], true);
    }

    /// Starts playing playlist item `i`.
    pub fn play_index(&mut self, i: usize) {
        let Some(item) = self.playlist.items().get(i).cloned() else {
            return;
        };
        self.save_resume();
        self.playlist.set_current(Some(i));
        let resume = if self.settings.general.resume_playback
            && self.settings.privacy.save_resume_positions
        {
            self.library
                .as_ref()
                .and_then(|l| l.resume(&item.source).ok().flatten())
        } else {
            None
        };
        self.p.resumed_from = resume;
        self.p.source = Some(item.source.clone());
        self.p.position = resume.unwrap_or(MediaTime::ZERO);
        self.p.info = None;
        self.p.tracks.clear();
        self.p.buffered = None;
        self.p.hw = None;
        self.picture = PictureSettings {
            aspect: self.settings.video.default_aspect,
            ..Default::default()
        };
        self.ui.scrub = None;
        self.ui.subtitle_tex = None;
        self.engine.send(Command::Open {
            source: item.source,
            start_at: resume,
            autoplay: self.settings.playback.autoplay,
        });
        self.update_title();
    }

    pub fn play_entry(&mut self, src: MediaSource, replace: bool) {
        self.open_many(vec![PathOrUrl::Url(src)], replace);
    }

    pub fn update_title(&self) {
        let title = match (&self.p.info, &self.p.source) {
            (Some(i), s) => format!("{} — {APP_NAME}", media_title(i, s.as_ref())),
            (None, Some(s)) if self.p.state == PlaybackState::Opening => {
                format!("{} — {APP_NAME}", s.display_name())
            }
            _ => APP_NAME.to_owned(),
        };
        self.ctx
            .send_viewport_cmd(egui::ViewportCommand::Title(title));
    }

    /// Stores the resume position of the current item (or clears it when
    /// near the start or end).
    pub fn save_resume(&mut self) {
        self.p.last_resume_save = Instant::now();
        if !(self.settings.privacy.save_resume_positions && self.settings.privacy.keep_history) {
            return;
        }
        let Some(src) = self.p.source.clone() else {
            return;
        };
        let Some(dur) = self.p.info.as_ref().and_then(|i| i.duration) else {
            return;
        };
        if !self.p.state.is_loaded() {
            return;
        }
        let pos = self.p.position;
        let tail = MediaTime::from_micros((dur.as_micros() / 20).max(15_000_000));
        let keep = (pos >= RESUME_MIN && pos + tail < dur).then_some(pos);
        self.library_do(|l| l.set_resume(&src, keep));
        self.ui.recent_cache = None;
    }

    // -- transport ------------------------------------------------------------

    pub fn has_media(&self) -> bool {
        self.p.state.is_loaded() || self.p.state == PlaybackState::Opening
    }

    pub fn duration(&self) -> Option<MediaTime> {
        self.p
            .info
            .as_ref()
            .and_then(|i| i.duration)
            .filter(|d| d.as_micros() > 0)
    }

    pub fn seekable(&self) -> bool {
        self.p.info.as_ref().is_some_and(|i| i.seekable)
    }

    pub fn chapters(&self) -> &[Chapter] {
        self.p.info.as_ref().map_or(&[], |i| &i.chapters)
    }

    pub fn toggle_play(&mut self) {
        match self.p.state {
            PlaybackState::Playing => self.engine.send(Command::Pause),
            PlaybackState::Paused | PlaybackState::Ended => self.engine.send(Command::Play),
            PlaybackState::Stopped | PlaybackState::Error | PlaybackState::Idle => {
                if let Some(i) = self
                    .playlist
                    .current_index()
                    .or((!self.playlist.is_empty()).then_some(0))
                {
                    self.play_index(i);
                } else {
                    self.file_dialog(DialogPurpose::OpenFiles);
                }
            }
            PlaybackState::Opening => {}
        }
    }

    pub fn stop(&mut self) {
        self.save_resume();
        self.engine.send(Command::Stop);
    }

    pub fn seek_to(&mut self, t: MediaTime, mode: SeekMode) {
        if !self.seekable() {
            return;
        }
        let t = match self.duration() {
            Some(d) => t.clamp_to(MediaTime::ZERO, d),
            None => t.max(MediaTime::ZERO),
        };
        self.p.position = t;
        self.engine.send(Command::Seek { target: t, mode });
    }

    pub fn seek_mode(&self) -> SeekMode {
        if self.settings.playback.precise_seek {
            SeekMode::Exact
        } else {
            SeekMode::Keyframe
        }
    }

    pub fn seek_by(&mut self, secs: i64) {
        if !self.seekable() {
            return;
        }
        let target = self.p.position + MediaTime::from_millis(secs * 1000);
        self.seek_to(target, self.seek_mode());
        let sign = if secs >= 0 { "+" } else { "−" };
        self.osd(format!("{sign}{} s", secs.abs()));
    }

    pub fn set_volume(&mut self, v: f32) {
        let v = if v.is_finite() {
            (v * 100.0).round() / 100.0
        } else {
            1.0
        }
        .clamp(0.0, 1.5);
        self.p.volume = v;
        self.engine.send(Command::SetVolume(v));
        if self.p.muted && v > 0.0 {
            self.set_muted(false);
        }
        self.mark_settings_dirty();
    }

    pub fn set_muted(&mut self, m: bool) {
        self.p.muted = m;
        self.engine.send(Command::SetMuted(m));
        self.mark_settings_dirty();
    }

    pub fn set_speed(&mut self, s: f64) {
        let s = if s.is_finite() {
            s.clamp(0.25, 4.0)
        } else {
            1.0
        };
        self.p.speed = s;
        self.engine.send(Command::SetSpeed(s));
    }

    pub fn step_speed(&mut self, up: bool) {
        let cur = self.p.speed;
        let next = if up {
            SPEEDS
                .iter()
                .copied()
                .find(|&s| s > cur + 1e-6)
                .unwrap_or(4.0)
        } else {
            SPEEDS
                .iter()
                .rev()
                .copied()
                .find(|&s| s < cur - 1e-6)
                .unwrap_or(0.25)
        };
        self.set_speed(next);
        self.osd(format!("Speed {}", format_speed(next)));
    }

    pub fn select_audio(&mut self, id: Option<TrackId>) {
        self.p.audio = id;
        self.engine.send(Command::SelectAudio(id));
    }

    pub fn select_subtitle(&mut self, id: Option<TrackId>) {
        self.p.subtitle = id;
        self.ui.subtitle_tex = None;
        self.engine.send(Command::SelectSubtitle(id));
    }

    pub fn tracks(&self, kind: TrackKind) -> Vec<TrackInfo> {
        self.p
            .tracks
            .iter()
            .filter(|t| t.kind == kind)
            .cloned()
            .collect()
    }

    fn cycle_track(&mut self, kind: TrackKind) {
        let tracks = self.tracks(kind);
        if tracks.is_empty() {
            self.osd(if kind == TrackKind::Audio {
                "No audio tracks"
            } else {
                "No subtitles"
            });
            return;
        }
        let cur = if kind == TrackKind::Audio {
            self.p.audio
        } else {
            self.p.subtitle
        };
        let idx = cur.and_then(|c| tracks.iter().position(|t| t.id == c));
        // Subtitles cycle through "off"; audio does not.
        let next = match (idx, kind) {
            (None, _) => Some(0),
            (Some(i), _) if i + 1 < tracks.len() => Some(i + 1),
            (Some(_), TrackKind::Subtitle) => None,
            (Some(_), _) => Some(0),
        };
        let id = next.map(|i| tracks[i].id);
        let label = next.map_or_else(|| "Off".to_owned(), |i| tracks[i].label(i));
        if kind == TrackKind::Audio {
            self.select_audio(id);
            self.osd(format!("Audio: {label}"));
        } else {
            self.select_subtitle(id);
            self.osd(format!("Subtitles: {label}"));
        }
    }

    pub fn set_audio_delay(&mut self, d: MediaTime) {
        let d = d.clamp_to(
            MediaTime::from_millis(-30_000),
            MediaTime::from_millis(30_000),
        );
        self.p.audio_delay = d;
        self.engine.send(Command::SetAudioDelay(d));
    }

    pub fn set_subtitle_delay(&mut self, d: MediaTime) {
        let d = d.clamp_to(
            MediaTime::from_millis(-600_000),
            MediaTime::from_millis(600_000),
        );
        self.p.subtitle_delay = d;
        self.engine.send(Command::SetSubtitleDelay(d));
    }

    pub fn toggle_ab(&mut self) {
        let pos = self.p.position;
        match self.p.ab {
            (None, _) => {
                self.p.ab = (Some(pos), None);
                self.osd(format!("Loop start {}", pos.clock()));
            }
            (Some(a), None) if pos > a + MediaTime::from_millis(200) => {
                self.p.ab = (Some(a), Some(pos));
                self.engine.send(Command::SetAbLoop(Some((a, pos))));
                self.osd(format!("Looping {} – {}", a.clock(), pos.clock()));
            }
            _ => {
                self.p.ab = (None, None);
                self.engine.send(Command::SetAbLoop(None));
                self.osd("Loop off");
            }
        }
    }

    pub fn chapter_index_at(&self, t: MediaTime) -> Option<usize> {
        self.chapters().iter().rposition(|c| c.start <= t)
    }

    fn chapter_step(&mut self, forward: bool) {
        let pos = self.p.position;
        let ch = self.chapters().to_vec();
        if ch.is_empty() {
            return;
        }
        let target = if forward {
            ch.iter()
                .find(|c| c.start > pos + MediaTime::from_millis(500))
        } else {
            match self.chapter_index_at(pos) {
                Some(i) if pos - ch[i].start > MediaTime::from_millis(3000) => ch.get(i),
                Some(i) if i > 0 => ch.get(i - 1),
                _ => ch.first(),
            }
        };
        if let Some(c) = target {
            let title = c.title.clone();
            self.seek_to(c.start, SeekMode::Exact);
            if !title.is_empty() {
                self.osd(title);
            }
        }
    }

    pub fn next_item(&mut self) {
        if let Some(i) = self.playlist.next(false) {
            self.play_index(i);
        }
    }

    pub fn previous_item(&mut self) {
        // Like most players: restart the item unless near its beginning.
        if self.p.position > MediaTime::from_millis(5000) && self.seekable() {
            self.seek_to(MediaTime::ZERO, SeekMode::Exact);
        } else if let Some(i) = self.playlist.previous() {
            self.play_index(i);
        }
    }

    pub fn set_dsp(&mut self) {
        let a = &self.settings.audio;
        self.engine.send(Command::SetAudioDsp(AudioDsp {
            eq_enabled: a.eq_enabled,
            eq_bands: a.eq_bands,
            eq_preamp: a.eq_preamp,
            balance: a.balance,
            channel_mode: a.channel_mode,
            normalize: a.normalize,
            // The engine adds the media's ReplayGain itself.
            replaygain_db: 0.0,
        }));
        self.mark_settings_dirty();
    }

    pub fn toggle_fullscreen(&mut self) {
        let fs = !self.ui.fullscreen;
        self.set_fullscreen(fs);
    }

    pub fn set_fullscreen(&mut self, fs: bool) {
        self.ui.fullscreen = fs;
        self.ctx
            .send_viewport_cmd(egui::ViewportCommand::Fullscreen(fs));
    }

    pub fn set_on_top(&mut self, on: bool) {
        self.ui.on_top = on;
        self.ctx
            .send_viewport_cmd(egui::ViewportCommand::WindowLevel(if on {
                egui::WindowLevel::AlwaysOnTop
            } else {
                egui::WindowLevel::Normal
            }));
    }

    pub fn screenshot_dir(&self) -> PathBuf {
        self.settings
            .video
            .screenshot_dir
            .clone()
            .unwrap_or_else(|| self.paths.screenshots.clone())
    }

    pub fn screenshot(&mut self) {
        let Some(frame) = self.presenter.current_frame() else {
            self.osd("Nothing to capture");
            return;
        };
        let dir = self.screenshot_dir();
        let (fmt, ext) = match self.settings.video.screenshot_format {
            ScreenshotFormat::Png => (ImageFormat::Png, "png"),
            ScreenshotFormat::Jpeg => (ImageFormat::Jpeg, "jpg"),
        };
        let stem = self
            .p
            .source
            .as_ref()
            .map(|s| s.display_name())
            .unwrap_or_else(|| "Screenshot".into());
        let stem: String = stem
            .rsplit_once('.')
            .map_or(stem.as_str(), |(a, _)| a)
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || " -_".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .take(80)
            .collect();
        let pos = self.p.position.as_millis().max(0);
        let name = format!(
            "{stem} {:02}-{:02}-{:02}.{:03}.{ext}",
            pos / 3_600_000,
            pos / 60_000 % 60,
            pos / 1000 % 60,
            pos % 1000
        );
        let tx = self.jobs_tx.clone();
        let ctx = self.ctx.clone();
        let r = std::thread::Builder::new()
            .name("aether-screenshot".into())
            .spawn(move || {
                let res = save_shot(&frame, &dir, &name, fmt);
                let _ = tx.send(Job::Screenshot(res));
                ctx.request_repaint();
            });
        if r.is_err() {
            self.toast(
                ToastKind::Error,
                "Screenshot failed: cannot start worker".into(),
            );
        }
    }

    pub fn copy_location(&self) {
        if let Some(s) = &self.p.source {
            self.ctx.copy_text(s.to_string());
        }
    }

    // -- actions ---------------------------------------------------------------

    pub fn perform(&mut self, a: Action) {
        let large = i64::from(self.settings.playback.seek_step_large_s.max(1));
        let small = i64::from(self.settings.playback.seek_step_s.max(1));
        match a {
            Action::TogglePlay => self.toggle_play(),
            Action::Stop => self.stop(),
            Action::SeekForward => self.seek_by(small),
            Action::SeekBackward => self.seek_by(-small),
            Action::SeekForwardLarge => self.seek_by(large),
            Action::SeekBackwardLarge => self.seek_by(-large),
            Action::StepFrame => {
                if self.p.state == PlaybackState::Playing {
                    self.engine.send(Command::Pause);
                }
                self.engine.send(Command::StepFrame);
            }
            Action::VolumeUp | Action::VolumeDown => {
                let d = if a == Action::VolumeUp { 0.05 } else { -0.05 };
                self.set_volume(self.p.volume + d);
                self.osd(format!("Volume {:.0}%", self.p.volume * 100.0));
            }
            Action::ToggleMute => {
                self.set_muted(!self.p.muted);
                self.osd(if self.p.muted { "Muted" } else { "Unmuted" });
            }
            Action::ToggleFullscreen => self.toggle_fullscreen(),
            Action::Escape => self.escape(),
            Action::NextItem => self.next_item(),
            Action::PreviousItem => self.previous_item(),
            Action::NextChapter => self.chapter_step(true),
            Action::PreviousChapter => self.chapter_step(false),
            Action::CycleSubtitles => self.cycle_track(TrackKind::Subtitle),
            Action::CycleAudio => self.cycle_track(TrackKind::Audio),
            Action::SubtitleDelayUp | Action::SubtitleDelayDown => {
                let d = if a == Action::SubtitleDelayUp {
                    100
                } else {
                    -100
                };
                self.set_subtitle_delay(self.p.subtitle_delay + MediaTime::from_millis(d));
                self.osd(format!(
                    "Subtitle delay {} ms",
                    self.p.subtitle_delay.as_millis()
                ));
            }
            Action::AudioDelayUp | Action::AudioDelayDown => {
                let d = if a == Action::AudioDelayUp { 50 } else { -50 };
                self.set_audio_delay(self.p.audio_delay + MediaTime::from_millis(d));
                self.osd(format!("Audio delay {} ms", self.p.audio_delay.as_millis()));
            }
            Action::SpeedUp => self.step_speed(true),
            Action::SpeedDown => self.step_speed(false),
            Action::SpeedReset => {
                self.set_speed(1.0);
                self.osd("Speed 1×");
            }
            Action::ToggleAbLoop => self.toggle_ab(),
            Action::Screenshot => self.screenshot(),
            Action::OpenFile => self.file_dialog(DialogPurpose::OpenFiles),
            Action::OpenFolder => self.file_dialog(DialogPurpose::OpenFolder),
            Action::OpenUrl => {
                self.ui.url_open = true;
                self.ui.url_error = None;
            }
            Action::GoToTime => {
                if self.seekable() {
                    self.ui.goto_open = true;
                    self.ui.goto_text = self.p.position.clock();
                    self.ui.goto_error = false;
                }
            }
            Action::Preferences => self.ui.prefs_open = !self.ui.prefs_open,
            Action::ToggleSidebar => self.ui.show_sidebar = !self.ui.show_sidebar,
            Action::TogglePlaylist => {
                if self.ui.show_sidebar && self.ui.sidebar_tab == SidebarTab::Playlist {
                    self.ui.show_sidebar = false;
                } else {
                    self.ui.show_sidebar = true;
                    self.ui.sidebar_tab = SidebarTab::Playlist;
                }
            }
            Action::MediaInfo => self.ui.info_open = !self.ui.info_open,
            Action::Effects => self.ui.effects_open = !self.ui.effects_open,
            Action::ToggleStats => self.ui.show_stats = !self.ui.show_stats,
            Action::ToggleOnTop => {
                let on = !self.ui.on_top;
                self.set_on_top(on);
                self.osd(if on { "Float on top" } else { "Normal window" });
            }
            Action::Quit => self.ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        }
        if matches!(a, Action::ToggleSidebar | Action::TogglePlaylist) {
            self.mark_settings_dirty();
        }
    }

    fn escape(&mut self) {
        let ui = &mut self.ui;
        if ui.fullscreen {
            self.set_fullscreen(false);
        } else if ui.url_open {
            ui.url_open = false;
        } else if ui.goto_open {
            ui.goto_open = false;
        } else if ui.prefs_open {
            ui.prefs_open = false;
        } else if ui.effects_open {
            ui.effects_open = false;
        } else if ui.info_open {
            ui.info_open = false;
        } else if ui.about_open {
            ui.about_open = false;
        }
    }

    /// Reads keyboard shortcuts and dropped files. Matching key events are
    /// removed so that widgets do not also react to them (e.g. Space must
    /// not also "click" a focused button).
    pub fn handle_input(&mut self) {
        let ctx = self.ctx.clone();
        let typing = ctx.egui_wants_keyboard_input();
        let any_motion =
            ctx.input(|i| i.pointer.delta() != egui::Vec2::ZERO || !i.events.is_empty());
        if any_motion {
            self.ui.last_activity = Instant::now();
        }
        if let Some(action) = self.ui.recording {
            let rec = ctx.input_mut(|i| {
                let mut found = None;
                i.events.retain(|e| match e {
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } if found.is_none() => match keys::chord(*key, *modifiers) {
                        Some(c) => {
                            found = Some(c);
                            false
                        }
                        None => true,
                    },
                    _ => true,
                });
                found
            });
            if let Some(c) = rec {
                self.ui.recording = None;
                if c.key != "Escape" || c.mods != Default::default() {
                    self.bind(action, c);
                }
            }
            return;
        }
        if !typing {
            let keymap = &self.keymap;
            let actions: Vec<Action> = ctx.input_mut(|i| {
                let mut out = Vec::new();
                i.events.retain(|e| match e {
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        repeat,
                        ..
                    } => {
                        let Some(a) =
                            keys::chord(*key, *modifiers).and_then(|c| keymap.action_for(&c))
                        else {
                            return true;
                        };
                        if !*repeat || repeatable(a) {
                            out.push(a);
                        }
                        false
                    }
                    _ => true,
                });
                out
            });
            for a in actions {
                self.perform(a);
            }
        }
        let dropped: Vec<PathOrUrl> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .map(PathOrUrl::Path)
                .collect()
        });
        if !dropped.is_empty() {
            // Dropping only subtitles onto a playing video adds them.
            let replace = !ctx.input(|i| i.modifiers.shift);
            self.open_many(dropped, replace);
        }
    }

    /// Assigns `chord` to `action` (removing it from any other action).
    pub fn bind(&mut self, action: Action, chord: Chord) {
        for &other in Action::ALL {
            if other != action && self.keymap.chords(other).contains(&chord) {
                let rest: Vec<Chord> = self
                    .keymap
                    .chords(other)
                    .iter()
                    .filter(|c| **c != chord)
                    .cloned()
                    .collect();
                self.keymap.set(other, rest);
            }
        }
        let mut list = self.keymap.chords(action).to_vec();
        if !list.contains(&chord) {
            list.insert(0, chord);
            list.truncate(2);
        }
        self.keymap.set(action, list);
        self.mark_settings_dirty();
    }
}

fn repeatable(a: Action) -> bool {
    matches!(
        a,
        Action::SeekForward
            | Action::SeekBackward
            | Action::SeekForwardLarge
            | Action::SeekBackwardLarge
            | Action::StepFrame
            | Action::VolumeUp
            | Action::VolumeDown
            | Action::SubtitleDelayUp
            | Action::SubtitleDelayDown
            | Action::AudioDelayUp
            | Action::AudioDelayDown
    )
}

fn save_shot(
    frame: &VideoFrame,
    dir: &Path,
    name: &str,
    fmt: ImageFormat,
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join(name);
    aether_engine::save_screenshot(frame, &path, fmt)?;
    Ok(path)
}

/// A command-line or drag-and-drop item.
#[derive(Debug, Clone)]
pub enum PathOrUrl {
    Path(PathBuf),
    Url(MediaSource),
}

impl PathOrUrl {
    fn parse(s: &str, app: &mut App) -> Option<Self> {
        match MediaSource::parse(s) {
            Ok(MediaSource::File(p)) => Some(Self::Path(p)),
            Ok(u) => Some(Self::Url(u)),
            Err(e) => {
                app.toast(ToastKind::Error, format!("Cannot open “{s}”: {e}"));
                None
            }
        }
    }
}

/// Best title for display: the title tag, else the file/URL name.
pub fn media_title(info: &MediaInfo, source: Option<&MediaSource>) -> String {
    let tag = info.tag("title").map(str::trim).filter(|t| !t.is_empty());
    match (
        tag,
        info.tag("artist").map(str::trim).filter(|a| !a.is_empty()),
    ) {
        (Some(t), Some(a)) if info.is_audio_only() => format!("{a} — {t}"),
        (Some(t), _) => t.to_owned(),
        _ => source
            .map(|s| s.display_name())
            .unwrap_or_else(|| info.title.clone()),
    }
}

pub fn format_speed(s: f64) -> String {
    let t = format!("{s:.2}");
    let t = t.trim_end_matches('0').trim_end_matches('.');
    format!("{t}×")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_labels() {
        assert_eq!(format_speed(1.0), "1×");
        assert_eq!(format_speed(1.25), "1.25×");
        assert_eq!(format_speed(0.5), "0.5×");
    }

    #[test]
    fn titles_prefer_tags() {
        let mut info = MediaInfo {
            title: "x".into(),
            ..Default::default()
        };
        let src = MediaSource::file("/m/clip.mkv");
        assert_eq!(media_title(&info, Some(&src)), "clip.mkv");
        info.metadata.push(("TITLE".into(), "Song".into()));
        info.metadata.push(("artist".into(), "Band".into()));
        assert_eq!(
            media_title(&info, Some(&src)),
            "Band — Song",
            "audio-only shows the artist"
        );
    }
}
