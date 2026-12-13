//! Secondary windows and dialogs: Settings, Effects and Filters, Media
//! Information, About, Open Location, Go to Time and confirmations.

use crate::app::{App, DialogPurpose, EffectsTab, PrefsSection, format_speed};
use crate::theme::{self, Palette, accent_name, space};
use aether_core::keymap::{Action, KeyMap};
use aether_core::player::{AspectMode, ChannelMode, Deinterlace, TrackKind};
use aether_core::playlist::RepeatMode;
use aether_core::settings::{
    Accent, EQ_FREQUENCIES, EQ_PRESETS, HwDecode, ReplayGainMode, Rgba, ScreenshotFormat, Theme,
    Toggle3,
};
use aether_core::time::{format_bitrate, format_bytes};
use aether_core::{MediaSource, MediaTime};
use eframe::egui::{self, Color32, Id, RichText};

/// Places a floating window inside `bounds` (the area below the menu bar),
/// centred the first time it opens.
fn placed<'a>(w: egui::Window<'a>, bounds: egui::Rect) -> egui::Window<'a> {
    w.constrain_to(bounds)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(bounds.center())
}

pub fn all(app: &mut App, ctx: &egui::Context, p: &Palette, bounds: egui::Rect) {
    if app.ui.prefs_open {
        preferences(app, ctx, p, bounds);
    }
    if app.ui.effects_open {
        effects(app, ctx, p, bounds);
    }
    if app.ui.info_open {
        media_info(app, ctx, p, bounds);
    }
    if app.ui.about_open {
        about(app, ctx, p, bounds);
    }
    if app.ui.url_open {
        open_url(app, ctx, p);
    }
    if app.ui.goto_open {
        go_to_time(app, ctx, p);
    }
    if app.ui.confirm_clear_history {
        confirm_clear(app, ctx, p);
    }
}

#[cfg(target_os = "linux")]
const MEDIA_CONTROLS_HINT: &str =
    "Lets media keys and the desktop's media widget control playback (MPRIS).";
#[cfg(not(target_os = "linux"))]
const MEDIA_CONTROLS_HINT: &str = "Not yet available on this platform.";

fn section_title(ui: &mut egui::Ui, text: &str) {
    ui.add_space(space::S);
    ui.label(RichText::new(text).strong().size(14.0));
    ui.add_space(2.0);
}

fn hint(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.label(RichText::new(text).small().color(p.text_tertiary));
}

/// A two-column form row.
fn row<R>(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.label(label);
    let r = add(ui);
    ui.end_row();
    r
}

fn combo<T: PartialEq + Copy>(
    ui: &mut egui::Ui,
    id: &str,
    value: &mut T,
    options: &[(T, &str)],
) -> bool {
    let before = *value;
    let current = options
        .iter()
        .find(|(v, _)| v == value)
        .map_or("—", |(_, l)| *l);
    egui::ComboBox::from_id_salt(id)
        .selected_text(current)
        .show_ui(ui, |ui| {
            for (v, l) in options {
                ui.selectable_value(value, *v, *l);
            }
        });
    before != *value
}

fn color_edit(ui: &mut egui::Ui, c: &mut Rgba) -> bool {
    let mut a = [c.r(), c.g(), c.b(), c.a()];
    let r = ui.color_edit_button_srgba_unmultiplied(&mut a).changed();
    if r {
        *c = Rgba::from_rgba(a[0], a[1], a[2], a[3]);
    }
    r
}

fn languages_edit(ui: &mut egui::Ui, langs: &mut Vec<String>) -> bool {
    let mut text = langs.join(", ");
    let r = ui
        .add(
            egui::TextEdit::singleline(&mut text)
                .hint_text("e.g. eng, fre")
                .desired_width(220.0),
        )
        .on_hover_text("ISO 639 codes or names, most preferred first");
    if r.changed() {
        *langs = text
            .split(',')
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        true
    } else {
        false
    }
}

fn preferences(app: &mut App, ctx: &egui::Context, p: &Palette, bounds: egui::Rect) {
    let mut open = true;
    let mut changed = false;
    placed(egui::Window::new("Settings"), bounds)
        .id(Id::unique("prefs"))
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_size([700.0, 500.0])
        .min_width(560.0)
        .show(ctx, |ui| {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(150.0);
                    for (s, l) in [
                        (PrefsSection::General, "General"),
                        (PrefsSection::Appearance, "Appearance"),
                        (PrefsSection::Playback, "Playback"),
                        (PrefsSection::Video, "Video"),
                        (PrefsSection::Audio, "Audio"),
                        (PrefsSection::Subtitles, "Subtitles"),
                        (PrefsSection::Network, "Network"),
                        (PrefsSection::Privacy, "Privacy"),
                        (PrefsSection::Shortcuts, "Shortcuts"),
                        (PrefsSection::Advanced, "Advanced"),
                    ] {
                        let sel = app.ui.prefs_section == s;
                        if ui
                            .add_sized([146.0, 28.0], egui::Button::new(l).selected(sel).frame(sel))
                            .clicked()
                        {
                            app.ui.prefs_section = s;
                        }
                    }
                });
                ui.separator();
                ui.vertical(|ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            changed |= match app.ui.prefs_section {
                                PrefsSection::General => general(app, ui, p),
                                PrefsSection::Appearance => appearance(app, ui, p),
                                PrefsSection::Playback => playback(app, ui, p),
                                PrefsSection::Video => video(app, ui, p),
                                PrefsSection::Audio => audio(app, ui, p),
                                PrefsSection::Subtitles => subtitles(app, ui, p),
                                PrefsSection::Network => network(app, ui, p),
                                PrefsSection::Privacy => privacy(app, ui, p),
                                PrefsSection::Shortcuts => shortcuts(app, ui, p),
                                PrefsSection::Advanced => advanced(app, ui, p),
                            };
                        });
                });
            });
        });
    if changed {
        app.settings_changed();
    }
    if !open {
        app.ui.prefs_open = false;
        app.ui.recording = None;
    }
}

fn grid(id: &str) -> egui::Grid {
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([24.0, 10.0])
        .min_col_width(170.0)
}

fn general(app: &mut App, ui: &mut egui::Ui, p: &Palette) -> bool {
    let g = &mut app.settings.general;
    let mut c = false;
    section_title(ui, "General");
    grid("pg").show(ui, |ui| {
        row(ui, "Resume", |ui| {
            c |= ui
                .checkbox(&mut g.resume_playback, "Continue where I left off")
                .changed()
        });
        row(ui, "Series", |ui| {
            c |= ui
                .checkbox(
                    &mut g.auto_next_episode,
                    "Play the next episode automatically",
                )
                .changed()
        });
        row(ui, "Folders", |ui| {
            c |= ui
                .checkbox(
                    &mut g.open_folder_recursive,
                    "Include subfolders when opening a folder",
                )
                .changed()
        });
        row(ui, "Window", |ui| {
            ui.vertical(|ui| {
                c |= ui
                    .checkbox(&mut g.pause_when_minimized, "Pause when minimized")
                    .changed();
                c |= ui
                    .checkbox(
                        &mut g.remember_window_size,
                        "Reopen at the last window size",
                    )
                    .changed();
            });
        });
        row(ui, "System", |ui| {
            ui.vertical(|ui| {
                c |= ui
                    .checkbox(
                        &mut g.system_media_controls,
                        "Show in system media controls",
                    )
                    .on_hover_text(MEDIA_CONTROLS_HINT)
                    .changed();
                c |= ui
                    .checkbox(
                        &mut g.inhibit_screensaver,
                        "Keep the screen on while a video plays",
                    )
                    .changed();
            });
        });
        row(ui, "Recent items", |ui| {
            c |= ui
                .checkbox(&mut g.remember_recent, "Show recent items")
                .changed();
        });
        row(ui, "Recent list length", |ui| {
            c |= ui
                .add(egui::DragValue::new(&mut g.max_recent).range(0..=200))
                .changed()
        });
    });
    hint(ui, p, "Resume positions are kept only on this computer.");
    if c {
        app.invalidate_library();
    }
    c
}

fn appearance(app: &mut App, ui: &mut egui::Ui, p: &Palette) -> bool {
    let a = &mut app.settings.appearance;
    let mut c = false;
    section_title(ui, "Appearance");
    grid("pa").show(ui, |ui| {
        row(ui, "Theme", |ui| {
            ui.horizontal(|ui| {
                for (t, l) in [
                    (Theme::System, "System"),
                    (Theme::Light, "Light"),
                    (Theme::Dark, "Dark"),
                ] {
                    c |= ui.selectable_value(&mut a.theme, t, l).changed();
                }
            })
        });
        row(ui, "Accent colour", |ui| {
            ui.horizontal(|ui| {
                for acc in Accent::ALL {
                    let col = theme::accent_color(acc, p.dark);
                    let (r, resp) =
                        ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::click());
                    resp.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::Role::RadioButton,
                            true,
                            a.accent == acc,
                            accent_name(acc),
                        )
                    });
                    ui.painter().circle_filled(r.center(), 9.0, col);
                    if a.accent == acc {
                        ui.painter().circle_stroke(
                            r.center(),
                            11.0,
                            egui::Stroke::new(2.0, p.text),
                        );
                    }
                    if resp.on_hover_text(accent_name(acc)).clicked() {
                        a.accent = acc;
                        c = true;
                    }
                }
            })
        });
        row(ui, "Interface size", |ui| {
            c |= ui
                .add(
                    egui::Slider::new(&mut a.ui_scale, 0.75..=2.0)
                        .step_by(0.05)
                        .fixed_decimals(2)
                        .suffix("×"),
                )
                .changed()
        });
        row(ui, "Reduce motion", |ui| {
            c |= combo(
                ui,
                "rm",
                &mut a.reduce_motion,
                &[
                    (Toggle3::System, "System"),
                    (Toggle3::On, "On"),
                    (Toggle3::Off, "Off"),
                ],
            )
        });
        row(ui, "Contrast", |ui| {
            c |= ui
                .checkbox(&mut a.high_contrast, "Increase contrast")
                .changed()
        });
        row(ui, "Hide controls after", |ui| {
            c |= ui
                .add(
                    egui::Slider::new(&mut a.controls_autohide_ms, 500..=10_000)
                        .step_by(250.0)
                        .suffix(" ms"),
                )
                .changed()
        });
        row(ui, "Time display", |ui| {
            c |= ui
                .checkbox(&mut a.show_remaining_time, "Show remaining time")
                .changed()
        });
    });
    c
}

fn playback(app: &mut App, ui: &mut egui::Ui, _p: &Palette) -> bool {
    let pb = &mut app.settings.playback;
    let mut c = false;
    section_title(ui, "Playback");
    grid("pp").show(ui, |ui| {
        row(ui, "Start", |ui| {
            c |= ui
                .checkbox(&mut pb.autoplay, "Start playing when media opens")
                .changed()
        });
        row(ui, "Default speed", |ui| {
            let mut s = pb.default_speed;
            egui::ComboBox::from_id_salt("dspeed")
                .selected_text(format_speed(s))
                .show_ui(ui, |ui| {
                    for v in crate::app::SPEEDS {
                        ui.selectable_value(&mut s, v, format_speed(v));
                    }
                });
            if s != pb.default_speed {
                pb.default_speed = s;
                c = true;
            }
        });
        row(ui, "Short skip", |ui| {
            c |= ui
                .add(
                    egui::DragValue::new(&mut pb.seek_step_s)
                        .range(1..=600)
                        .suffix(" s"),
                )
                .changed()
        });
        row(ui, "Long skip", |ui| {
            c |= ui
                .add(
                    egui::DragValue::new(&mut pb.seek_step_large_s)
                        .range(1..=3600)
                        .suffix(" s"),
                )
                .changed()
        });
        row(ui, "Seeking", |ui| {
            c |= ui
                .checkbox(
                    &mut pb.precise_seek,
                    "Precise (slower; lands on the exact frame)",
                )
                .changed()
        });
        row(ui, "Speed changes", |ui| {
            c |= ui
                .checkbox(&mut pb.pitch_correction, "Keep the audio pitch")
                .changed()
        });
        row(ui, "Repeat", |ui| {
            c |= combo(
                ui,
                "rep",
                &mut pb.repeat,
                &[
                    (RepeatMode::Off, "Off"),
                    (RepeatMode::All, "All"),
                    (RepeatMode::One, "Current item"),
                ],
            )
        });
        row(ui, "Shuffle", |ui| {
            c |= ui
                .checkbox(&mut pb.shuffle, "Shuffle the playlist")
                .changed()
        });
    });
    c
}

fn video(app: &mut App, ui: &mut egui::Ui, p: &Palette) -> bool {
    let mut c = false;
    let mut pick_dir = false;
    let mut send_deint = None;
    {
        let v = &mut app.settings.video;
        section_title(ui, "Video");
        grid("pv").show(ui, |ui| {
            row(ui, "Hardware decoding", |ui| {
                c |= combo(
                    ui,
                    "hw",
                    &mut v.hardware_decoding,
                    &[(HwDecode::Auto, "Automatic"), (HwDecode::Off, "Off")],
                )
            });
            row(ui, "Deinterlacing", |ui| {
                let ch = combo(
                    ui,
                    "deint",
                    &mut v.deinterlace,
                    &[
                        (Deinterlace::Auto, "Automatic"),
                        (Deinterlace::On, "Always"),
                        (Deinterlace::Off, "Off"),
                    ],
                );
                if ch {
                    send_deint = Some(v.deinterlace);
                }
                c |= ch;
            });
            row(ui, "Default aspect ratio", |ui| {
                let opts: Vec<(AspectMode, &str)> =
                    AspectMode::PRESETS.iter().map(|(l, m)| (*m, *l)).collect();
                c |= combo(ui, "aspect", &mut v.default_aspect, &opts);
            });
            row(ui, "Window", |ui| {
                c |= ui
                    .checkbox(&mut v.always_on_top, "Float on top of other windows")
                    .changed()
            });
            row(ui, "Screenshot format", |ui| {
                c |= combo(
                    ui,
                    "shotfmt",
                    &mut v.screenshot_format,
                    &[
                        (ScreenshotFormat::Png, "PNG"),
                        (ScreenshotFormat::Jpeg, "JPEG"),
                    ],
                )
            });
            row(ui, "Screenshot folder", |ui| {
                ui.horizontal(|ui| {
                    let label = v.screenshot_dir.as_ref().map_or_else(
                        || "Pictures (default)".to_owned(),
                        |d| d.display().to_string(),
                    );
                    ui.label(RichText::new(label).small());
                    if ui.small_button("Choose…").clicked() {
                        pick_dir = true;
                    }
                    if v.screenshot_dir.is_some() && ui.small_button("Default").clicked() {
                        v.screenshot_dir = None;
                        c = true;
                    }
                });
            });
        });
        hint(
            ui,
            p,
            "Hardware decoding changes apply to the next file you open.",
        );
    }
    if let Some(d) = send_deint {
        app.engine.send(aether_core::Command::SetDeinterlace(d));
    }
    if c && app.settings.video.always_on_top != app.ui.on_top {
        let on = app.settings.video.always_on_top;
        app.set_on_top(on);
    }
    if pick_dir {
        app.file_dialog(DialogPurpose::ScreenshotFolder);
    }
    c
}

fn audio(app: &mut App, ui: &mut egui::Ui, p: &Palette) -> bool {
    let mut c = false;
    if app.p.devices.is_empty() {
        app.p.devices = aether_engine::audio_devices();
    }
    let devices = app.p.devices.clone();
    let mut device_changed = false;
    let a = &mut app.settings.audio;
    section_title(ui, "Audio");
    grid("pau").show(ui, |ui| {
        row(ui, "Output device", |ui| {
            let cur = a.device.clone().unwrap_or_else(|| "System default".into());
            egui::ComboBox::from_id_salt("dev")
                .width(240.0)
                .selected_text(cur)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(a.device.is_none(), "System default")
                        .clicked()
                    {
                        a.device = None;
                        device_changed = true;
                    }
                    for d in &devices {
                        if ui
                            .selectable_label(a.device.as_deref() == Some(d), d)
                            .clicked()
                        {
                            a.device = Some(d.clone());
                            device_changed = true;
                        }
                    }
                });
        });
        row(ui, "Preferred languages", |ui| {
            c |= languages_edit(ui, &mut a.preferred_languages)
        });
        row(ui, "ReplayGain", |ui| {
            c |= combo(
                ui,
                "rg",
                &mut a.replaygain,
                &[
                    (ReplayGainMode::Off, "Off"),
                    (ReplayGainMode::Track, "Track"),
                    (ReplayGainMode::Album, "Album"),
                ],
            )
        });
        row(ui, "Loudness", |ui| {
            c |= ui.checkbox(&mut a.normalize, "Normalize volume").changed()
        });
    });
    hint(
        ui,
        p,
        "Equalizer, balance and channels are in Effects and Filters.",
    );
    if device_changed {
        app.engine.send(aether_core::Command::SetAudioDevice(
            app.settings.audio.device.clone(),
        ));
        c = true;
    }
    c
}

fn subtitles(app: &mut App, ui: &mut egui::Ui, p: &Palette) -> bool {
    let s = &mut app.settings.subtitles;
    let mut c = false;
    section_title(ui, "Subtitles");
    grid("ps").show(ui, |ui| {
        row(ui, "Loading", |ui| {
            c |= ui
                .checkbox(
                    &mut s.auto_load,
                    "Load matching subtitle files automatically",
                )
                .changed()
        });
        row(ui, "Default", |ui| {
            c |= ui
                .checkbox(&mut s.enabled_by_default, "Show subtitles by default")
                .changed()
        });
        row(ui, "Preferred languages", |ui| {
            c |= languages_edit(ui, &mut s.preferred_languages)
        });
        row(ui, "Text encoding", |ui| {
            let mut auto = s.encoding.eq_ignore_ascii_case("auto") || s.encoding.is_empty();
            ui.horizontal(|ui| {
                if ui.checkbox(&mut auto, "Detect").changed() {
                    s.encoding = if auto {
                        "auto".into()
                    } else {
                        "windows-1252".into()
                    };
                    c = true;
                }
                if !auto {
                    c |= ui
                        .add(egui::TextEdit::singleline(&mut s.encoding).desired_width(130.0))
                        .changed();
                }
            });
        });
    });
    section_title(ui, "Style");
    grid("pss").show(ui, |ui| {
        row(ui, "Font", |ui| {
            c |= ui
                .add(
                    egui::TextEdit::singleline(&mut s.font_family)
                        .hint_text("Default (sans-serif)")
                        .desired_width(200.0),
                )
                .changed()
        });
        row(ui, "Size", |ui| {
            c |= ui
                .add(
                    egui::Slider::new(&mut s.font_scale, 0.3..=4.0)
                        .step_by(0.05)
                        .suffix("×"),
                )
                .changed()
        });
        row(ui, "Bold", |ui| c |= ui.checkbox(&mut s.bold, "").changed());
        row(ui, "Text colour", |ui| {
            c |= color_edit(ui, &mut s.text_color)
        });
        row(ui, "Outline", |ui| {
            ui.horizontal(|ui| {
                c |= color_edit(ui, &mut s.outline_color);
                c |= ui
                    .add(egui::Slider::new(&mut s.outline_width, 0.0..=10.0).step_by(0.5))
                    .changed();
            })
        });
        row(ui, "Background box", |ui| {
            ui.horizontal(|ui| {
                c |= ui.checkbox(&mut s.background, "").changed();
                ui.add_enabled_ui(s.background, |ui| {
                    c |= color_edit(ui, &mut s.background_color)
                });
            })
        });
        row(ui, "Position from bottom", |ui| {
            c |= ui
                .add(
                    egui::Slider::new(&mut s.position, 0.0..=100.0)
                        .step_by(1.0)
                        .suffix("%"),
                )
                .changed()
        });
        row(ui, "Styled subtitles", |ui| {
            c |= ui
                .checkbox(
                    &mut s.override_ass,
                    "Apply this style to ASS/SSA subtitles too",
                )
                .changed()
        });
    });
    hint(
        ui,
        p,
        "Style changes apply immediately to the subtitles on screen.",
    );
    c
}

fn network(app: &mut App, ui: &mut egui::Ui, p: &Palette) -> bool {
    let n = &mut app.settings.network;
    let mut c = false;
    section_title(ui, "Network");
    grid("pn").show(ui, |ui| {
        row(ui, "Buffer", |ui| {
            c |= ui
                .add(
                    egui::Slider::new(&mut n.caching_ms, 0..=60_000)
                        .step_by(100.0)
                        .suffix(" ms"),
                )
                .changed()
        });
        row(ui, "Timeout", |ui| {
            c |= ui
                .add(egui::Slider::new(&mut n.timeout_s, 1..=300).suffix(" s"))
                .changed()
        });
        row(ui, "Reconnect", |ui| {
            c |= ui
                .checkbox(&mut n.reconnect, "Reconnect when a stream drops")
                .changed()
        });
        row(ui, "User agent", |ui| {
            let mut ua = n.user_agent.clone().unwrap_or_default();
            if ui
                .add(
                    egui::TextEdit::singleline(&mut ua)
                        .hint_text("FFmpeg default")
                        .desired_width(260.0),
                )
                .changed()
            {
                n.user_agent = (!ua.trim().is_empty()).then_some(ua);
                c = true;
            }
        });
    });
    hint(ui, p, "Changes apply to the next stream you open.");
    c
}

fn privacy(app: &mut App, ui: &mut egui::Ui, p: &Palette) -> bool {
    let pr = &mut app.settings.privacy;
    let mut c = false;
    section_title(ui, "Privacy");
    grid("ppr").show(ui, |ui| {
        row(ui, "History", |ui| {
            c |= ui
                .checkbox(&mut pr.keep_history, "Remember what I play")
                .changed()
        });
        row(ui, "Positions", |ui| {
            ui.add_enabled_ui(pr.keep_history, |ui| {
                c |= ui
                    .checkbox(&mut pr.save_resume_positions, "Remember playback positions")
                    .changed()
            });
        });
    });
    ui.add_space(space::S);
    if ui.button("Clear History and Positions…").clicked() {
        app.ui.confirm_clear_history = true;
    }
    ui.add_space(space::S);
    hint(
        ui,
        p,
        "Aether Player has no telemetry, accounts or online lookups. History, positions and the library are \
         stored only in a local database on this computer.",
    );
    if c {
        app.invalidate_library();
    }
    c
}

fn shortcuts(app: &mut App, ui: &mut egui::Ui, p: &Palette) -> bool {
    section_title(ui, "Keyboard Shortcuts");
    hint(
        ui,
        p,
        "Click a shortcut, then press the new key combination. Esc cancels.",
    );
    let conflicts = app.keymap.conflicts();
    for (chord, actions) in &conflicts {
        let names: Vec<&str> = actions.iter().map(|a| a.label()).collect();
        ui.colored_label(
            p.warning,
            format!("{} is used by: {}", chord.display(), names.join(", ")),
        );
    }
    let defaults = KeyMap::defaults();
    let mut changed = false;
    egui::Grid::new("keys")
        .num_columns(3)
        .striped(true)
        .spacing([16.0, 6.0])
        .show(ui, |ui| {
            for &a in Action::ALL {
                ui.label(a.label());
                let recording = app.ui.recording == Some(a);
                let text = if recording {
                    "Press keys…".to_owned()
                } else {
                    let c: Vec<String> = app.keymap.chords(a).iter().map(|c| c.display()).collect();
                    if c.is_empty() {
                        "—".into()
                    } else {
                        c.join("   ")
                    }
                };
                let r = ui.add_sized([180.0, 22.0], egui::Button::new(text).selected(recording));
                if r.clicked() {
                    app.ui.recording = if recording { None } else { Some(a) };
                }
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !app.keymap.chords(a).is_empty(),
                            egui::Button::new("Clear").small(),
                        )
                        .clicked()
                    {
                        app.keymap.set(a, Vec::new());
                        changed = true;
                    }
                    let is_default = app.keymap.chords(a) == defaults.chords(a);
                    if ui
                        .add_enabled(!is_default, egui::Button::new("Reset").small())
                        .clicked()
                    {
                        app.keymap.set(a, defaults.chords(a).to_vec());
                        changed = true;
                    }
                });
                ui.end_row();
            }
        });
    ui.add_space(space::S);
    if ui.button("Restore All Defaults").clicked() {
        app.keymap = KeyMap::defaults();
        changed = true;
    }
    if changed {
        app.mark_settings_dirty();
    }
    false
}

fn advanced(app: &mut App, ui: &mut egui::Ui, p: &Palette) -> bool {
    let ad = &mut app.settings.advanced;
    let mut c = false;
    section_title(ui, "Advanced");
    grid("pad").show(ui, |ui| {
        row(ui, "Decoder threads", |ui| {
            c |= ui
                .add(egui::DragValue::new(&mut ad.decoder_threads).range(0..=64))
                .changed();
        });
        row(ui, "Read-ahead limit", |ui| {
            c |= ui
                .add(
                    egui::DragValue::new(&mut ad.max_packet_queue_mb)
                        .range(4..=2048)
                        .suffix(" MB"),
                )
                .changed()
        });
        row(ui, "Log level", |ui| {
            egui::ComboBox::from_id_salt("log")
                .selected_text(ad.log_level.clone())
                .show_ui(ui, |ui| {
                    for l in ["error", "warn", "info", "debug", "trace"] {
                        c |= ui
                            .selectable_value(&mut ad.log_level, l.to_owned(), l)
                            .changed();
                    }
                });
        });
        row(ui, "FFmpeg messages", |ui| {
            c |= ui
                .checkbox(&mut ad.ffmpeg_log, "Include in the log")
                .changed()
        });
        row(ui, "Statistics", |ui| {
            c |= ui
                .checkbox(&mut ad.show_stats_overlay, "Show at startup")
                .changed()
        });
    });
    hint(
        ui,
        p,
        "0 decoder threads = automatic. Log level changes apply after restarting.",
    );
    ui.add_space(space::S);
    ui.label(
        RichText::new(format!("Settings file: {}", app.paths.settings.display()))
            .small()
            .color(p.text_tertiary),
    );
    ui.label(
        RichText::new(format!("Library: {}", app.paths.library.display()))
            .small()
            .color(p.text_tertiary),
    );
    c
}

fn effects(app: &mut App, ctx: &egui::Context, p: &Palette, bounds: egui::Rect) {
    let mut open = true;
    placed(egui::Window::new("Effects and Filters"), bounds)
        .id(Id::unique("effects"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(560.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                for (t, l) in [
                    (EffectsTab::Equalizer, "Equalizer"),
                    (EffectsTab::Audio, "Audio"),
                    (EffectsTab::Picture, "Picture"),
                    (EffectsTab::Sync, "Synchronization"),
                ] {
                    ui.selectable_value(&mut app.ui.effects_tab, t, l);
                }
            });
            ui.separator();
            match app.ui.effects_tab {
                EffectsTab::Equalizer => equalizer(app, ui, p),
                EffectsTab::Audio => audio_effects(app, ui, p),
                EffectsTab::Picture => picture(app, ui, p),
                EffectsTab::Sync => sync(app, ui, p),
            }
        });
    if !open {
        app.ui.effects_open = false;
    }
}

fn equalizer(app: &mut App, ui: &mut egui::Ui, p: &Palette) {
    let mut changed = false;
    let a = &mut app.settings.audio;
    ui.horizontal(|ui| {
        changed |= ui.checkbox(&mut a.eq_enabled, "Enable").changed();
        ui.add_space(space::L);
        ui.label("Preset");
        let mut preset = a.eq_preset.clone();
        egui::ComboBox::from_id_salt("eqp")
            .selected_text(if preset.is_empty() {
                "Custom".into()
            } else {
                preset.clone()
            })
            .show_ui(ui, |ui| {
                for (name, _) in EQ_PRESETS {
                    ui.selectable_value(&mut preset, (*name).to_owned(), *name);
                }
            });
        if preset != a.eq_preset
            && let Some((_, bands)) = EQ_PRESETS.iter().find(|(n, _)| *n == preset)
        {
            a.eq_bands = *bands;
            a.eq_preset = preset;
            a.eq_enabled = true;
            changed = true;
        }
    });
    ui.add_space(space::S);
    ui.add_enabled_ui(a.eq_enabled, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                changed |= ui
                    .add(
                        egui::Slider::new(&mut a.eq_preamp, -12.0..=12.0)
                            .vertical()
                            .step_by(0.5)
                            .show_value(false),
                    )
                    .on_hover_text(format!("Preamp {:+.1} dB", a.eq_preamp))
                    .changed();
                ui.label(RichText::new("Pre").small());
            });
            ui.separator();
            for (i, f) in EQ_FREQUENCIES.iter().enumerate() {
                ui.vertical(|ui| {
                    let r = ui
                        .add(
                            egui::Slider::new(&mut a.eq_bands[i], -12.0..=12.0)
                                .vertical()
                                .step_by(0.5)
                                .show_value(false),
                        )
                        .on_hover_text(format!("{:+.1} dB", a.eq_bands[i]));
                    r.widget_info(|| {
                        egui::WidgetInfo::slider(true, f64::from(a.eq_bands[i]), freq_label(*f))
                    });
                    if r.changed() {
                        a.eq_preset = String::new();
                        changed = true;
                    }
                    ui.label(RichText::new(freq_label(*f)).small());
                });
            }
        });
    });
    hint(ui, p, "Gains are in decibels (±12 dB).");
    if changed {
        app.set_dsp();
    }
}

fn freq_label(f: f32) -> String {
    if f >= 1000.0 {
        format!("{}k", f / 1000.0)
    } else {
        format!("{f}")
    }
}

fn audio_effects(app: &mut App, ui: &mut egui::Ui, _p: &Palette) {
    let mut dsp = false;
    let mut cfg = false;
    {
        let a = &mut app.settings.audio;
        grid("ae").show(ui, |ui| {
            row(ui, "Balance", |ui| {
                dsp |= ui
                    .add(egui::Slider::new(&mut a.balance, -1.0..=1.0).step_by(0.05))
                    .changed();
            });
            row(ui, "Channels", |ui| {
                dsp |= combo(
                    ui,
                    "chm",
                    &mut a.channel_mode,
                    &[
                        (ChannelMode::Stereo, "Stereo"),
                        (ChannelMode::Mono, "Mono"),
                        (ChannelMode::Swap, "Reverse stereo"),
                        (ChannelMode::Left, "Left only"),
                        (ChannelMode::Right, "Right only"),
                    ],
                );
            });
            row(ui, "Loudness", |ui| {
                dsp |= ui.checkbox(&mut a.normalize, "Normalize volume").changed()
            });
        });
    }
    grid("ae2").show(ui, |ui| {
        row(ui, "Speed changes", |ui| {
            cfg |= ui
                .checkbox(
                    &mut app.settings.playback.pitch_correction,
                    "Keep the audio pitch",
                )
                .changed();
        });
    });
    if dsp {
        app.set_dsp();
    }
    if cfg {
        app.settings_changed();
    }
}

fn picture(app: &mut App, ui: &mut egui::Ui, p: &Palette) {
    let pic = &mut app.picture;
    grid("pic").show(ui, |ui| {
        row(ui, "Brightness", |ui| {
            ui.add(egui::Slider::new(&mut pic.brightness, -1.0..=1.0).step_by(0.01))
        });
        row(ui, "Contrast", |ui| {
            ui.add(egui::Slider::new(&mut pic.contrast, 0.0..=2.0).step_by(0.01))
        });
        row(ui, "Saturation", |ui| {
            ui.add(egui::Slider::new(&mut pic.saturation, 0.0..=2.0).step_by(0.01))
        });
        row(ui, "Gamma", |ui| {
            ui.add(egui::Slider::new(&mut pic.gamma, 0.1..=3.0).step_by(0.01))
        });
        row(ui, "Hue", |ui| {
            ui.add(
                egui::Slider::new(&mut pic.hue, -180.0..=180.0)
                    .step_by(1.0)
                    .suffix("°"),
            )
        });
        row(ui, "Zoom", |ui| {
            ui.add(
                egui::Slider::new(&mut pic.zoom, 0.25..=4.0)
                    .step_by(0.05)
                    .suffix("×"),
            )
        });
    });
    *pic = pic.sanitized();
    ui.horizontal(|ui| {
        if ui
            .add_enabled(!pic.color_is_neutral(), egui::Button::new("Reset Colours"))
            .clicked()
        {
            let d = aether_core::player::PictureSettings::default();
            pic.brightness = d.brightness;
            pic.contrast = d.contrast;
            pic.saturation = d.saturation;
            pic.gamma = d.gamma;
            pic.hue = d.hue;
        }
    });
    hint(
        ui,
        p,
        "Adjustments apply to this session's picture and are not saved.",
    );
}

fn delay_editor(ui: &mut egui::Ui, label: &str, value: MediaTime, range: i64) -> Option<MediaTime> {
    let mut ms = value.as_millis();
    let mut out = None;
    row(ui, label, |ui| {
        ui.horizontal(|ui| {
            if ui
                .add(
                    egui::DragValue::new(&mut ms)
                        .range(-range..=range)
                        .speed(10.0)
                        .suffix(" ms"),
                )
                .changed()
            {
                out = Some(MediaTime::from_millis(ms));
            }
            if ui
                .add_enabled(ms != 0, egui::Button::new("Reset").small())
                .clicked()
            {
                out = Some(MediaTime::ZERO);
            }
        });
    });
    out
}

fn sync(app: &mut App, ui: &mut egui::Ui, p: &Palette) {
    let loaded = app.p.state.is_loaded();
    ui.add_enabled_ui(loaded, |ui| {
        let mut audio = None;
        let mut subs = None;
        let mut speed = None;
        grid("sync").show(ui, |ui| {
            audio = delay_editor(ui, "Audio delay", app.p.audio_delay, 30_000);
            subs = delay_editor(ui, "Subtitle delay", app.p.subtitle_delay, 600_000);
            row(ui, "Speed", |ui| {
                let mut s = app.p.speed;
                if ui
                    .add(
                        egui::Slider::new(&mut s, 0.25..=4.0)
                            .logarithmic(true)
                            .step_by(0.01)
                            .suffix("×"),
                    )
                    .changed()
                {
                    speed = Some(s);
                }
            });
        });
        if let Some(d) = audio {
            app.set_audio_delay(d);
        }
        if let Some(d) = subs {
            app.set_subtitle_delay(d);
        }
        if let Some(s) = speed {
            app.set_speed(s);
        }
    });
    hint(
        ui,
        p,
        "Positive audio delay plays sound later; positive subtitle delay shows text later.",
    );
}

fn kv(ui: &mut egui::Ui, p: &Palette, k: &str, v: impl Into<String>) {
    ui.label(RichText::new(k).color(p.text_secondary));
    ui.add(egui::Label::new(v.into()).wrap());
    ui.end_row();
}

fn media_info(app: &mut App, ctx: &egui::Context, p: &Palette, bounds: egui::Rect) {
    let mut open = true;
    let Some(info) = app.p.info.clone() else {
        app.ui.info_open = false;
        return;
    };
    let source = app.p.source.clone();
    placed(egui::Window::new("Media Information"), bounds)
        .id(Id::unique("info"))
        .open(&mut open)
        .collapsible(false)
        .default_size([520.0, 460.0])
        .resizable(true)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    section_title(ui, "General");
                    egui::Grid::new("ig")
                        .num_columns(2)
                        .spacing([16.0, 4.0])
                        .show(ui, |ui| {
                            kv(
                                ui,
                                p,
                                "Title",
                                crate::app::media_title(&info, source.as_ref()),
                            );
                            if let Some(s) = &source {
                                kv(ui, p, "Location", s.location_for_display());
                                if let Some(size) = s
                                    .as_path()
                                    .and_then(|p| std::fs::metadata(p).ok())
                                    .map(|m| m.len())
                                {
                                    kv(ui, p, "File size", format_bytes(size));
                                }
                            }
                            let container = if info.container_long.is_empty() {
                                info.container.clone()
                            } else {
                                format!("{} ({})", info.container_long, info.container)
                            };
                            kv(ui, p, "Format", container);
                            kv(
                                ui,
                                p,
                                "Duration",
                                info.duration
                                    .map_or_else(|| "Live / unknown".into(), |d| d.precise()),
                            );
                            if let Some(b) = info.bit_rate {
                                kv(ui, p, "Bit rate", format_bitrate(b));
                            }
                            kv(ui, p, "Seekable", if info.seekable { "Yes" } else { "No" });
                            kv(
                                ui,
                                p,
                                "Decoder",
                                app.p.hw.clone().map_or_else(
                                    || "Software".into(),
                                    |h| format!("Hardware ({h})"),
                                ),
                            );
                        });
                    for (kind, title) in [
                        (TrackKind::Video, "Video"),
                        (TrackKind::Audio, "Audio"),
                        (TrackKind::Subtitle, "Subtitles"),
                    ] {
                        let tracks: Vec<_> = info.tracks_of(kind).collect();
                        if tracks.is_empty() {
                            continue;
                        }
                        section_title(ui, title);
                        for (i, t) in tracks.iter().enumerate() {
                            egui::Frame::new()
                                .fill(p.surface)
                                .corner_radius(theme::radius::CONTROL)
                                .inner_margin(egui::Margin::same(8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(RichText::new(t.label(i)).strong());
                                    let codec = if t.codec_long.is_empty() {
                                        t.codec.clone()
                                    } else {
                                        format!("{} ({})", t.codec_long, t.codec)
                                    };
                                    let mut line = vec![codec];
                                    if !t.details.is_empty() {
                                        line.push(t.details.clone());
                                    }
                                    if let Some(b) = t.bit_rate {
                                        line.push(format_bitrate(b));
                                    }
                                    if t.default {
                                        line.push("default".into());
                                    }
                                    ui.label(
                                        RichText::new(line.join(" · "))
                                            .small()
                                            .color(p.text_secondary),
                                    );
                                });
                            ui.add_space(4.0);
                        }
                    }
                    if !info.chapters.is_empty() {
                        section_title(ui, "Chapters");
                        egui::Grid::new("ich")
                            .num_columns(2)
                            .spacing([16.0, 2.0])
                            .show(ui, |ui| {
                                for (i, c) in info.chapters.iter().enumerate() {
                                    let t = if c.title.is_empty() {
                                        format!("Chapter {}", i + 1)
                                    } else {
                                        c.title.clone()
                                    };
                                    kv(ui, p, &c.start.clock(), t);
                                }
                            });
                    }
                    if !info.metadata.is_empty() {
                        section_title(ui, "Tags");
                        egui::Grid::new("imd")
                            .num_columns(2)
                            .spacing([16.0, 2.0])
                            .show(ui, |ui| {
                                for (k, v) in info.metadata.iter().take(200) {
                                    kv(ui, p, k, v.chars().take(500).collect::<String>());
                                }
                            });
                    }
                });
        });
    if !open {
        app.ui.info_open = false;
    }
}

fn about(app: &mut App, ctx: &egui::Context, p: &Palette, bounds: egui::Rect) {
    let mut open = true;
    placed(egui::Window::new(format!("About {}", aether_core::APP_NAME)), bounds)
        .id(Id::unique("about"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(420.0)
        .show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(aether_core::APP_NAME).size(22.0).strong());
                ui.label(RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION"))).color(p.text_secondary));
                ui.add_space(space::S);
                ui.label("A private, open-source media player.");
            });
            ui.add_space(space::S);
            egui::Grid::new("about").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                kv(ui, p, "License", "GNU GPL 3.0 or later");
                kv(ui, p, "FFmpeg", format!("{} — {}", aether_engine::ffmpeg_versions(), aether_engine::ffmpeg_license()));
                kv(ui, p, "Interface", "egui / wgpu (MIT or Apache-2.0)");
                kv(ui, p, "Subtitles", "libass (ISC)");
                kv(ui, p, "Library", "SQLite (public domain)");
            });
            ui.add_space(space::S);
            ui.label(
                RichText::new(
                    "Independent project; not affiliated with VideoLAN or VLC. No telemetry is collected.",
                )
                .small()
                .color(p.text_tertiary),
            );
        });
    if !open {
        app.ui.about_open = false;
    }
}

fn modal_frame(p: &Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(p.elevated)
        .corner_radius(theme::radius::WINDOW)
        .inner_margin(egui::Margin::same(20))
        .stroke(egui::Stroke::new(1.0, p.separator))
}

fn open_url(app: &mut App, ctx: &egui::Context, p: &Palette) {
    let mut submit = false;
    let mut cancel = false;
    let r = egui::Modal::new(Id::unique("url-modal"))
        .frame(modal_frame(p))
        .show(ctx, |ui| {
            ui.set_width(460.0);
            ui.label(RichText::new("Open Location").size(16.0).strong());
            ui.add_space(space::S);
            let te = ui.add(
                egui::TextEdit::singleline(&mut app.ui.url_text)
                    .hint_text("https://…, rtsp://… or a file path")
                    .desired_width(f32::INFINITY),
            );
            te.request_focus();
            if te.changed() {
                app.ui.url_error = None;
            }
            if te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                submit = true;
            }
            if let Some(e) = &app.ui.url_error {
                ui.colored_label(p.danger, e);
            }
            hint(
                ui,
                p,
                "Supported: HTTP(S), HLS, DASH, RTSP, RTMP, RTP/UDP, SMB, FTP and SFTP.",
            );
            ui.add_space(space::S);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Open").color(p.on_accent))
                                .fill(p.accent),
                        )
                        .clicked()
                    {
                        submit = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        });
    if submit {
        match MediaSource::parse(&app.ui.url_text) {
            Ok(src) => {
                app.ui.url_open = false;
                app.open_source(src);
            }
            Err(e) => app.ui.url_error = Some(e.to_string()),
        }
    }
    if cancel || r.should_close() {
        app.ui.url_open = false;
    }
}

fn go_to_time(app: &mut App, ctx: &egui::Context, p: &Palette) {
    let mut submit = false;
    let mut cancel = false;
    let dur = app.duration();
    let r = egui::Modal::new(Id::unique("goto-modal"))
        .frame(modal_frame(p))
        .show(ctx, |ui| {
            ui.set_width(300.0);
            ui.label(RichText::new("Go to Time").size(16.0).strong());
            ui.add_space(space::S);
            let te = ui.add(
                egui::TextEdit::singleline(&mut app.ui.goto_text)
                    .hint_text("H:MM:SS")
                    .desired_width(f32::INFINITY),
            );
            te.request_focus();
            if te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                submit = true;
            }
            if app.ui.goto_error {
                ui.colored_label(p.danger, "Enter a time such as 1:23:45 or 90");
            }
            if let Some(d) = dur {
                hint(ui, p, &format!("Duration {}", d.clock()));
            }
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Go").color(p.on_accent))
                                .fill(p.accent),
                        )
                        .clicked()
                    {
                        submit = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        });
    if submit {
        match MediaTime::parse_clock(&app.ui.goto_text) {
            Some(t) => {
                app.ui.goto_open = false;
                app.seek_to(t, aether_core::player::SeekMode::Exact);
            }
            None => app.ui.goto_error = true,
        }
    }
    if cancel || r.should_close() {
        app.ui.goto_open = false;
    }
}

fn confirm_clear(app: &mut App, ctx: &egui::Context, p: &Palette) {
    let mut done = false;
    let r = egui::Modal::new(Id::unique("clear-modal")).frame(modal_frame(p)).show(ctx, |ui| {
        ui.set_width(360.0);
        ui.label(RichText::new("Clear history?").size(16.0).strong());
        ui.add_space(space::S);
        ui.label("Recent items and saved playback positions will be erased. Library folders are kept.");
        ui.add_space(space::M);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(egui::Button::new(RichText::new("Clear").color(Color32::WHITE)).fill(p.danger)).clicked() {
                    app.library_do(|l| l.clear_history());
                    app.invalidate_library();
                    done = true;
                }
                if ui.button("Cancel").clicked() {
                    done = true;
                }
            });
        });
    });
    if done || r.should_close() {
        app.ui.confirm_clear_history = false;
    }
}
