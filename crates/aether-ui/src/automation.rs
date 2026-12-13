//! Development aid (cargo feature `dev-automation`, off by default):
//! drives the real interface from a script so screens can be captured
//! and checked without a person at the keyboard.
//!
//! `AETHER_SCRIPT=<file>` names a script with one command per line:
//! `wait <ms>`, `snap <name>` (writes `<AETHER_SNAPSHOT_DIR>/<name>.ppm`),
//! `action <id>` (a key-map action id such as `preferences`),
//! `open <path-or-url>`, `seek <seconds>`, `prefs <section>`,
//! `sidebar <playlist|library|recent>`, `effects <tab>`, `theme <system|light|dark>`,
//! `size <w> <h>`, `quit`. Lines starting with `#` are ignored.

use crate::app::{App, EffectsTab, PrefsSection, SidebarTab};
use aether_core::keymap::Action;
use aether_core::player::SeekMode;
use aether_core::settings::Theme;
use aether_core::{MediaSource, MediaTime};
use eframe::egui;
use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub struct Script {
    steps: VecDeque<String>,
    resume_at: Instant,
    dir: PathBuf,
}

impl Script {
    pub fn from_env() -> Option<Self> {
        let path = std::env::var_os("AETHER_SCRIPT")?;
        let text = std::fs::read_to_string(&path).ok()?;
        let dir =
            std::env::var_os("AETHER_SNAPSHOT_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let steps = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(str::to_owned)
            .collect();
        Some(Self {
            steps,
            resume_at: Instant::now() + Duration::from_millis(800),
            dir,
        })
    }

    /// Runs due steps; call once per frame. Between steps it asks for one
    /// repaint at the next step's time instead of polling, so a long `wait`
    /// leaves the app as idle as it would be without the script (the
    /// performance measurements in docs/PERFORMANCE.md rely on this).
    pub fn tick(&mut self, app: &mut App, ctx: &egui::Context) {
        self.run_due(app, ctx);
        if !self.steps.is_empty() {
            ctx.request_repaint_after(self.resume_at.saturating_duration_since(Instant::now()));
        }
    }

    fn run_due(&mut self, app: &mut App, ctx: &egui::Context) {
        while Instant::now() >= self.resume_at {
            let Some(line) = self.steps.pop_front() else {
                return;
            };
            let (cmd, arg) = line
                .split_once(' ')
                .map_or((line.as_str(), ""), |(a, b)| (a, b.trim()));
            tracing::info!(target: "automation", "{line}");
            match cmd {
                "wait" => {
                    self.resume_at =
                        Instant::now() + Duration::from_millis(arg.parse().unwrap_or(500));
                    return;
                }
                "snap" => {
                    let path = self.dir.join(format!("{arg}.ppm"));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                        egui::ScreenshotCallback::new(move |img| {
                            if let Err(e) = write_ppm(&path, &img) {
                                tracing::error!("snapshot {}: {e}", path.display());
                            }
                        }),
                    ));
                    // Give the screenshot a few frames to complete.
                    self.resume_at = Instant::now() + Duration::from_millis(300);
                    return;
                }
                "action" => match Action::from_id(arg) {
                    Some(a) => app.perform(a),
                    None => tracing::error!("unknown action {arg}"),
                },
                "open" => match MediaSource::parse(arg) {
                    Ok(s) => app.open_source(s),
                    Err(e) => tracing::error!("{arg}: {e}"),
                },
                "seek" => app.seek_to(
                    MediaTime::from_secs_f64(arg.parse().unwrap_or(0.0)),
                    SeekMode::Exact,
                ),
                "prefs" => {
                    app.ui.prefs_open = true;
                    app.ui.prefs_section = match arg {
                        "appearance" => PrefsSection::Appearance,
                        "playback" => PrefsSection::Playback,
                        "video" => PrefsSection::Video,
                        "audio" => PrefsSection::Audio,
                        "subtitles" => PrefsSection::Subtitles,
                        "network" => PrefsSection::Network,
                        "privacy" => PrefsSection::Privacy,
                        "shortcuts" => PrefsSection::Shortcuts,
                        "advanced" => PrefsSection::Advanced,
                        _ => PrefsSection::General,
                    };
                }
                "close" => {
                    let ui = &mut app.ui;
                    (ui.prefs_open, ui.effects_open, ui.info_open, ui.about_open) =
                        (false, false, false, false);
                }
                "sidebar" => {
                    app.ui.show_sidebar = true;
                    app.ui.sidebar_tab = match arg {
                        "library" => SidebarTab::Library,
                        "recent" => SidebarTab::Recent,
                        _ => SidebarTab::Playlist,
                    };
                }
                "effects" => {
                    app.ui.effects_open = true;
                    app.ui.effects_tab = match arg {
                        "audio" => EffectsTab::Audio,
                        "picture" => EffectsTab::Picture,
                        "sync" => EffectsTab::Sync,
                        _ => EffectsTab::Equalizer,
                    };
                }
                "theme" => {
                    app.settings.appearance.theme = match arg {
                        "light" => Theme::Light,
                        "dark" => Theme::Dark,
                        _ => Theme::System,
                    };
                }
                "size" => {
                    let v: Vec<f32> = arg
                        .split_whitespace()
                        .filter_map(|s| s.parse().ok())
                        .collect();
                    if let [w, h] = v[..] {
                        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w, h)));
                    }
                }
                "activity" => app.ui.last_activity = Instant::now(),
                "quit" => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                other => tracing::error!("unknown automation command {other}"),
            }
        }
    }
}

fn write_ppm(path: &std::path::Path, img: &egui::ColorImage) -> std::io::Result<()> {
    let [w, h] = img.resolution();
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    write!(f, "P6\n{w} {h}\n255\n")?;
    for p in img.pixels() {
        f.write_all(&[p.r(), p.g(), p.b()])?;
    }
    f.flush()
}
