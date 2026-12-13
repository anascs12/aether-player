//! The menu bar, the video context menu and the shared submenus.

use crate::app::{App, DialogPurpose, EffectsTab, PrefsSection, SPEEDS, SidebarTab, format_speed};
use crate::icons::{self, ButtonStyle, Icon};
use aether_core::keymap::Action;
use aether_core::player::{AspectMode, ChannelMode, Command, Deinterlace, SeekMode, TrackKind};
use aether_core::playlist::RepeatMode;
use aether_core::{MediaTime, PlaybackState};
use eframe::egui;

/// A menu item showing its keyboard shortcut; runs the action on click.
fn action_item(app: &mut App, ui: &mut egui::Ui, a: Action, enabled: bool) {
    let shortcut = app
        .keymap
        .chords(a)
        .first()
        .map(|c| c.display())
        .unwrap_or_default();
    if ui
        .add_enabled(
            enabled,
            egui::Button::new(a.label()).shortcut_text(shortcut),
        )
        .clicked()
    {
        app.perform(a);
        ui.close();
    }
}

fn check_item(ui: &mut egui::Ui, label: &str, on: bool) -> bool {
    let r = ui.add(egui::Button::new(label).selected(on));
    if r.clicked() {
        ui.close();
        true
    } else {
        false
    }
}

pub fn menu_bar(app: &mut App, ui: &mut egui::Ui) {
    egui::MenuBar::new().ui(ui, |ui| {
        ui.menu_button("File", |ui| file_menu(app, ui));
        ui.menu_button("Playback", |ui| playback_menu(app, ui));
        ui.menu_button("Audio", |ui| audio_menu(app, ui));
        ui.menu_button("Video", |ui| video_menu(app, ui));
        ui.menu_button("Subtitles", |ui| subtitle_menu(app, ui));
        ui.menu_button("View", |ui| view_menu(app, ui));
        ui.menu_button("Help", |ui| help_menu(app, ui));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let p = crate::theme::palette(ui.ctx(), &app.settings.appearance);
            let st = ButtonStyle {
                size: 24.0,
                icon_scale: 0.7,
                color: p.text_secondary,
                hover_bg: if p.dark {
                    egui::Color32::from_white_alpha(18)
                } else {
                    egui::Color32::from_black_alpha(14)
                },
                active: None,
            };
            if icons::icon_button(ui, Icon::Settings, "Settings", st).clicked() {
                app.perform(Action::Preferences);
            }
            let pinned = app.ui.on_top.then_some(p.accent);
            if icons::icon_button(
                ui,
                Icon::Pin,
                "Float on Top",
                ButtonStyle {
                    active: pinned,
                    ..st
                },
            )
            .clicked()
            {
                app.perform(Action::ToggleOnTop);
            }
            let active = app.ui.show_sidebar.then_some(p.accent);
            if icons::icon_button(
                ui,
                Icon::Sidebar,
                "Show Sidebar",
                ButtonStyle { active, ..st },
            )
            .clicked()
            {
                app.perform(Action::ToggleSidebar);
            }
        });
    });
}

fn help_menu(app: &mut App, ui: &mut egui::Ui) {
    if ui.button("Keyboard Shortcuts").clicked() {
        app.ui.prefs_open = true;
        app.ui.prefs_section = PrefsSection::Shortcuts;
        ui.close();
    }
    if ui
        .button(format!("About {}", aether_core::APP_NAME))
        .clicked()
    {
        app.ui.about_open = true;
        ui.close();
    }
}

fn file_menu(app: &mut App, ui: &mut egui::Ui) {
    action_item(app, ui, Action::OpenFile, true);
    action_item(app, ui, Action::OpenFolder, true);
    action_item(app, ui, Action::OpenUrl, true);
    ui.menu_button("Open Recent", |ui| {
        let recent: Vec<_> = app.recent_entries().iter().take(15).cloned().collect();
        if recent.is_empty() {
            ui.add_enabled(false, egui::Button::new("No recent items"));
        }
        for e in recent {
            if ui
                .button(&e.title)
                .on_hover_text(e.source.location_for_display())
                .clicked()
            {
                app.play_entry(e.source, true);
                ui.close();
            }
        }
        ui.separator();
        if ui.button("Clear Recent Items…").clicked() {
            app.ui.confirm_clear_history = true;
            ui.close();
        }
    });
    ui.separator();
    if ui.button("Add to Playlist…").clicked() {
        app.file_dialog(DialogPurpose::AddToPlaylist);
        ui.close();
    }
    if ui
        .add_enabled(
            !app.playlist.is_empty(),
            egui::Button::new("Save Playlist…"),
        )
        .clicked()
    {
        app.file_dialog(DialogPurpose::SavePlaylist);
        ui.close();
    }
    ui.separator();
    if ui
        .add_enabled(app.has_media(), egui::Button::new("Close Media"))
        .clicked()
    {
        app.stop();
        ui.close();
    }
    action_item(app, ui, Action::Quit, true);
}

fn playback_menu(app: &mut App, ui: &mut egui::Ui) {
    let loaded = app.p.state.is_loaded();
    let label = if app.p.state == PlaybackState::Playing {
        "Pause"
    } else {
        "Play"
    };
    let shortcut = app
        .keymap
        .chords(Action::TogglePlay)
        .first()
        .map(|c| c.display())
        .unwrap_or_default();
    if ui
        .add(egui::Button::new(label).shortcut_text(shortcut))
        .clicked()
    {
        app.toggle_play();
        ui.close();
    }
    action_item(app, ui, Action::Stop, loaded);
    ui.separator();
    action_item(app, ui, Action::PreviousItem, !app.playlist.is_empty());
    action_item(
        app,
        ui,
        Action::NextItem,
        app.playlist.peek_next(false).is_some(),
    );
    ui.separator();
    let seekable = app.seekable();
    action_item(app, ui, Action::SeekForward, seekable);
    action_item(app, ui, Action::SeekBackward, seekable);
    action_item(app, ui, Action::SeekForwardLarge, seekable);
    action_item(app, ui, Action::SeekBackwardLarge, seekable);
    action_item(app, ui, Action::GoToTime, seekable);
    action_item(app, ui, Action::StepFrame, loaded && seekable);
    ui.separator();
    ui.menu_button("Speed", |ui| speed_items(app, ui));
    action_item(app, ui, Action::ToggleAbLoop, seekable);
    let chapters = app.chapters().to_vec();
    ui.add_enabled_ui(!chapters.is_empty(), |ui| {
        ui.menu_button("Chapters", |ui| {
            let cur = app.chapter_index_at(app.p.position);
            egui::ScrollArea::vertical()
                .max_height(360.0)
                .show(ui, |ui| {
                    for (i, c) in chapters.iter().enumerate() {
                        let title = if c.title.is_empty() {
                            format!("Chapter {}", i + 1)
                        } else {
                            c.title.clone()
                        };
                        if check_item(
                            ui,
                            &format!("{title}  ({})", c.start.clock()),
                            cur == Some(i),
                        ) {
                            app.seek_to(c.start, SeekMode::Exact);
                        }
                    }
                });
        });
    });
    ui.separator();
    ui.menu_button("Repeat", |ui| {
        for (m, l) in [
            (RepeatMode::Off, "Off"),
            (RepeatMode::All, "All"),
            (RepeatMode::One, "Current Item"),
        ] {
            if check_item(ui, l, app.settings.playback.repeat == m) {
                app.settings.playback.repeat = m;
                app.settings_changed();
            }
        }
    });
    if check_item(ui, "Shuffle", app.settings.playback.shuffle) {
        app.settings.playback.shuffle ^= true;
        app.settings_changed();
    }
}

fn speed_items(app: &mut App, ui: &mut egui::Ui) {
    for s in SPEEDS {
        if check_item(ui, &format_speed(s), (app.p.speed - s).abs() < 1e-6) {
            app.set_speed(s);
        }
    }
    ui.separator();
    action_item(app, ui, Action::SpeedUp, true);
    action_item(app, ui, Action::SpeedDown, true);
    action_item(app, ui, Action::SpeedReset, true);
}

/// Popup from the control bar's speed button.
pub fn speed_menu(app: &mut App, ui: &mut egui::Ui) {
    ui.label(egui::RichText::new("Speed").strong());
    ui.horizontal_wrapped(|ui| {
        ui.set_max_width(220.0);
        for s in [0.5, 0.75, 1.0, 1.25, 1.5, 2.0] {
            if ui
                .selectable_label((app.p.speed - s).abs() < 1e-6, format_speed(s))
                .clicked()
            {
                app.set_speed(s);
            }
        }
    });
    let mut sp = app.p.speed;
    if ui
        .add(
            egui::Slider::new(&mut sp, 0.25..=4.0)
                .logarithmic(true)
                .step_by(0.05)
                .suffix("×"),
        )
        .changed()
    {
        app.set_speed(sp);
    }
    ui.separator();
    let label = match app.p.ab {
        (None, _) => "Set Loop Start (A)",
        (Some(_), None) => "Set Loop End (B)",
        _ => "Clear A-B Loop",
    };
    if ui
        .add_enabled(app.seekable(), egui::Button::new(label))
        .clicked()
    {
        app.toggle_ab();
    }
    if check_item(
        ui,
        "Repeat Current Item",
        app.settings.playback.repeat == RepeatMode::One,
    ) {
        app.settings.playback.repeat = if app.settings.playback.repeat == RepeatMode::One {
            RepeatMode::Off
        } else {
            RepeatMode::One
        };
        app.settings_changed();
    }
}

pub fn audio_tracks(app: &mut App, ui: &mut egui::Ui) {
    let tracks = app.tracks(TrackKind::Audio);
    if tracks.is_empty() {
        ui.add_enabled(false, egui::Button::new("No audio tracks"));
    }
    for (i, t) in tracks.iter().enumerate() {
        if check_item(ui, &t.label(i), app.p.audio == Some(t.id)) {
            app.select_audio(Some(t.id));
        }
    }
    if !tracks.is_empty() && check_item(ui, "Disable Audio", app.p.audio.is_none()) {
        app.select_audio(None);
    }
    ui.separator();
    if ui
        .add_enabled(
            app.p.state.is_loaded(),
            egui::Button::new("Add Audio File…"),
        )
        .clicked()
    {
        app.file_dialog(DialogPurpose::ExternalAudio);
        ui.close();
    }
}

pub fn subtitle_tracks(app: &mut App, ui: &mut egui::Ui) {
    let tracks = app.tracks(TrackKind::Subtitle);
    if check_item(ui, "Off", app.p.subtitle.is_none()) {
        app.select_subtitle(None);
    }
    for (i, t) in tracks.iter().enumerate() {
        if check_item(ui, &t.label(i), app.p.subtitle == Some(t.id)) {
            app.select_subtitle(Some(t.id));
        }
    }
    ui.separator();
    if ui
        .add_enabled(
            app.p.state.is_loaded(),
            egui::Button::new("Add Subtitle File…"),
        )
        .clicked()
    {
        crate::view::add_subtitle(app);
        ui.close();
    }
    if app.p.subtitle_delay != MediaTime::ZERO
        && ui
            .button(format!(
                "Reset Delay ({} ms)",
                app.p.subtitle_delay.as_millis()
            ))
            .clicked()
    {
        app.set_subtitle_delay(MediaTime::ZERO);
        ui.close();
    }
}

fn audio_menu(app: &mut App, ui: &mut egui::Ui) {
    ui.menu_button("Audio Track", |ui| audio_tracks(app, ui));
    ui.menu_button("Output Device", |ui| {
        if app.p.devices.is_empty() {
            app.p.devices = aether_engine::audio_devices();
        }
        if check_item(ui, "System Default", app.settings.audio.device.is_none()) {
            app.settings.audio.device = None;
            app.engine.send(Command::SetAudioDevice(None));
            app.mark_settings_dirty();
        }
        for d in app.p.devices.clone() {
            if check_item(
                ui,
                &d,
                app.settings.audio.device.as_deref() == Some(d.as_str()),
            ) {
                app.settings.audio.device = Some(d.clone());
                app.engine.send(Command::SetAudioDevice(Some(d)));
                app.mark_settings_dirty();
            }
        }
        ui.separator();
        if ui.button("Refresh List").clicked() {
            app.p.devices = aether_engine::audio_devices();
        }
    });
    ui.separator();
    action_item(app, ui, Action::VolumeUp, true);
    action_item(app, ui, Action::VolumeDown, true);
    action_item(app, ui, Action::ToggleMute, true);
    ui.menu_button("Channels", |ui| {
        for (m, l) in [
            (ChannelMode::Stereo, "Stereo"),
            (ChannelMode::Mono, "Mono"),
            (ChannelMode::Swap, "Reverse Stereo"),
            (ChannelMode::Left, "Left Only"),
            (ChannelMode::Right, "Right Only"),
        ] {
            if check_item(ui, l, app.settings.audio.channel_mode == m) {
                app.settings.audio.channel_mode = m;
                app.set_dsp();
            }
        }
    });
    ui.separator();
    action_item(app, ui, Action::AudioDelayUp, app.p.state.is_loaded());
    action_item(app, ui, Action::AudioDelayDown, app.p.state.is_loaded());
    if ui
        .add_enabled(
            app.p.audio_delay != MediaTime::ZERO,
            egui::Button::new("Reset Audio Delay"),
        )
        .clicked()
    {
        app.set_audio_delay(MediaTime::ZERO);
        ui.close();
    }
    ui.separator();
    if ui.button("Equalizer…").clicked() {
        app.ui.effects_open = true;
        app.ui.effects_tab = EffectsTab::Equalizer;
        ui.close();
    }
}

/// Crop fractions that turn a `src` aspect picture into `target`.
pub fn crop_for(src: f64, target: f64) -> [f32; 4] {
    if src <= 0.0 || target <= 0.0 || (src - target).abs() < 1e-3 {
        return [0.0; 4];
    }
    if target > src {
        let f = ((1.0 - src / target) / 2.0) as f32;
        [0.0, f, 0.0, f]
    } else {
        let f = ((1.0 - target / src) / 2.0) as f32;
        [f, 0.0, f, 0.0]
    }
}

fn video_menu(app: &mut App, ui: &mut egui::Ui) {
    action_item(app, ui, Action::ToggleFullscreen, true);
    if check_item(ui, Action::ToggleOnTop.label(), app.ui.on_top) {
        let on = !app.ui.on_top;
        app.set_on_top(on);
    }
    ui.separator();
    ui.menu_button("Aspect Ratio", |ui| {
        for (l, m) in AspectMode::PRESETS {
            if check_item(ui, l, app.picture.aspect == *m) {
                app.picture.aspect = *m;
            }
        }
    });
    ui.menu_button("Crop", |ui| {
        let src = app
            .presenter
            .current_frame()
            .map(|f| f.display_aspect())
            .unwrap_or(16.0 / 9.0);
        for (l, t) in [
            ("None", 0.0),
            ("16:9", 16.0 / 9.0),
            ("4:3", 4.0 / 3.0),
            ("1.85:1", 1.85),
            ("2.35:1", 2.35),
        ] {
            let crop = if t == 0.0 { [0.0; 4] } else { crop_for(src, t) };
            if check_item(ui, l, app.picture.crop == crop) {
                app.picture.crop = crop;
            }
        }
    });
    ui.menu_button("Zoom", |ui| {
        for (l, z) in [
            ("50%", 0.5),
            ("100%", 1.0),
            ("125%", 1.25),
            ("150%", 1.5),
            ("200%", 2.0),
        ] {
            if check_item(ui, l, (app.picture.zoom - z).abs() < 1e-3) {
                app.picture.zoom = z;
            }
        }
    });
    ui.menu_button("Rotate", |ui| {
        for r in [0u32, 90, 180, 270] {
            if check_item(ui, &format!("{r}°"), app.picture.rotation == r) {
                app.picture.rotation = r;
            }
        }
    });
    if check_item(ui, "Flip Horizontally", app.picture.flip_h) {
        app.picture.flip_h ^= true;
    }
    if check_item(ui, "Flip Vertically", app.picture.flip_v) {
        app.picture.flip_v ^= true;
    }
    ui.menu_button("Deinterlace", |ui| {
        for (m, l) in [
            (Deinterlace::Auto, "Automatic"),
            (Deinterlace::On, "On"),
            (Deinterlace::Off, "Off"),
        ] {
            if check_item(ui, l, app.settings.video.deinterlace == m) {
                app.settings.video.deinterlace = m;
                app.engine.send(Command::SetDeinterlace(m));
                app.mark_settings_dirty();
            }
        }
    });
    ui.separator();
    action_item(app, ui, Action::Screenshot, app.p.state.is_loaded());
    if ui.button("Picture Adjustments…").clicked() {
        app.ui.effects_open = true;
        app.ui.effects_tab = EffectsTab::Picture;
        ui.close();
    }
    if ui
        .add_enabled(
            app.picture != Default::default(),
            egui::Button::new("Reset Picture"),
        )
        .clicked()
    {
        app.picture = aether_core::player::PictureSettings {
            aspect: app.settings.video.default_aspect,
            ..Default::default()
        };
        ui.close();
    }
}

fn subtitle_menu(app: &mut App, ui: &mut egui::Ui) {
    ui.menu_button("Subtitle Track", |ui| subtitle_tracks(app, ui));
    action_item(app, ui, Action::CycleSubtitles, app.p.state.is_loaded());
    ui.separator();
    action_item(app, ui, Action::SubtitleDelayUp, app.p.state.is_loaded());
    action_item(app, ui, Action::SubtitleDelayDown, app.p.state.is_loaded());
    if ui
        .add_enabled(
            app.p.subtitle_delay != MediaTime::ZERO,
            egui::Button::new("Reset Subtitle Delay"),
        )
        .clicked()
    {
        app.set_subtitle_delay(MediaTime::ZERO);
        ui.close();
    }
    ui.separator();
    if ui.button("Subtitle Style…").clicked() {
        app.ui.prefs_open = true;
        app.ui.prefs_section = PrefsSection::Subtitles;
        ui.close();
    }
}

fn view_menu(app: &mut App, ui: &mut egui::Ui) {
    if check_item(ui, "Sidebar", app.ui.show_sidebar) {
        app.perform(Action::ToggleSidebar);
    }
    for (tab, l) in [
        (SidebarTab::Playlist, "Playlist"),
        (SidebarTab::Library, "Library"),
        (SidebarTab::Recent, "Recent"),
    ] {
        if check_item(ui, l, app.ui.show_sidebar && app.ui.sidebar_tab == tab) {
            app.ui.show_sidebar = true;
            app.ui.sidebar_tab = tab;
            app.mark_settings_dirty();
        }
    }
    ui.separator();
    action_item(app, ui, Action::MediaInfo, app.p.info.is_some());
    if check_item(ui, Action::ToggleStats.label(), app.ui.show_stats) {
        app.ui.show_stats ^= true;
    }
    action_item(app, ui, Action::Effects, true);
    ui.separator();
    action_item(app, ui, Action::Preferences, true);
}

/// Right-click menu on the video.
pub fn context_menu(app: &mut App, ui: &mut egui::Ui) {
    if !app.has_media() {
        action_item(app, ui, Action::OpenFile, true);
        action_item(app, ui, Action::OpenUrl, true);
        return;
    }
    let label = if app.p.state == PlaybackState::Playing {
        "Pause"
    } else {
        "Play"
    };
    if ui.button(label).clicked() {
        app.toggle_play();
        ui.close();
    }
    action_item(app, ui, Action::ToggleFullscreen, true);
    ui.separator();
    ui.menu_button("Subtitles", |ui| subtitle_tracks(app, ui));
    ui.menu_button("Audio Track", |ui| audio_tracks(app, ui));
    ui.menu_button("Speed", |ui| speed_items(app, ui));
    ui.menu_button("Video", |ui| video_menu(app, ui));
    ui.separator();
    action_item(app, ui, Action::Screenshot, true);
    action_item(app, ui, Action::MediaInfo, app.p.info.is_some());
    if ui
        .add_enabled(app.p.source.is_some(), egui::Button::new("Copy Location"))
        .clicked()
    {
        app.copy_location();
        ui.close();
    }
    ui.separator();
    action_item(app, ui, Action::Effects, true);
    action_item(app, ui, Action::Preferences, true);
}

#[cfg(test)]
mod tests {
    use super::crop_for;

    #[test]
    fn crop_presets() {
        assert_eq!(crop_for(16.0 / 9.0, 16.0 / 9.0), [0.0; 4]);
        // 4:3 picture cropped to 16:9 loses 12.5% top and bottom.
        let c = crop_for(4.0 / 3.0, 16.0 / 9.0);
        assert!((c[1] - 0.125).abs() < 1e-4 && c[0] == 0.0 && c[1] == c[3]);
        // 16:9 cropped to 4:3 loses 12.5% each side.
        let c = crop_for(16.0 / 9.0, 4.0 / 3.0);
        assert!((c[0] - 0.125).abs() < 1e-4 && c[1] == 0.0);
    }
}
