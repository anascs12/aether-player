//! Window chrome around the video: the sidebar (playlist, library,
//! recent), the welcome screen and notifications.

use crate::app::{App, DialogPurpose, SidebarTab, ToastKind};
use crate::icons::{self, ButtonStyle, Icon};
use crate::theme::{self, Palette, radius, space};
use aether_core::keymap::Action;
use aether_library::{Entry, Kind, Sort};
use eframe::egui::{
    self, Align, Align2, Color32, Frame, Id, Layout, Margin, Order, RichText, Sense, Stroke, vec2,
};

fn small_button(p: &Palette) -> ButtonStyle {
    ButtonStyle {
        size: 26.0,
        icon_scale: 0.62,
        color: p.text_secondary,
        hover_bg: if p.dark {
            Color32::from_white_alpha(18)
        } else {
            Color32::from_black_alpha(14)
        },
        active: None,
    }
}

pub fn sidebar(app: &mut App, ui: &mut egui::Ui, p: &Palette) {
    ui.add_space(space::S);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for (tab, label) in [
            (SidebarTab::Playlist, "Playlist"),
            (SidebarTab::Library, "Library"),
            (SidebarTab::Recent, "Recent"),
        ] {
            let sel = app.ui.sidebar_tab == tab;
            let text = RichText::new(label).color(if sel { p.text } else { p.text_secondary });
            let r = ui.add(
                egui::Button::new(text)
                    .selected(sel)
                    .fill(if sel {
                        p.elevated
                    } else {
                        Color32::TRANSPARENT
                    })
                    .corner_radius(radius::CONTROL),
            );
            if r.clicked() {
                app.ui.sidebar_tab = tab;
            }
        }
    });
    ui.add_space(space::XS);
    ui.separator();
    match app.ui.sidebar_tab {
        SidebarTab::Playlist => playlist(app, ui, p),
        SidebarTab::Library => library(app, ui, p),
        SidebarTab::Recent => recent(app, ui, p),
    }
}

fn playlist(app: &mut App, ui: &mut egui::Ui, p: &Palette) {
    let st = small_button(p);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        if icons::icon_button(ui, Icon::Plus, "Add Files to Playlist", st).clicked() {
            app.file_dialog(DialogPurpose::AddToPlaylist);
        }
        let shuffle = app.settings.playback.shuffle;
        if icons::icon_button(
            ui,
            Icon::Shuffle,
            "Shuffle",
            ButtonStyle {
                active: shuffle.then_some(p.accent),
                ..st
            },
        )
        .clicked()
        {
            app.settings.playback.shuffle ^= true;
            app.settings_changed();
        }
        use aether_core::playlist::RepeatMode;
        let rep = app.settings.playback.repeat;
        let (icon, label) = match rep {
            RepeatMode::Off => (Icon::Repeat, "Repeat: Off"),
            RepeatMode::All => (Icon::Repeat, "Repeat: All"),
            RepeatMode::One => (Icon::RepeatOne, "Repeat: Current Item"),
        };
        let active = (rep != RepeatMode::Off).then_some(p.accent);
        if icons::icon_button(ui, icon, label, ButtonStyle { active, ..st }).clicked() {
            app.settings.playback.repeat = rep.cycle();
            app.settings_changed();
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_enabled_ui(!app.playlist.is_empty(), |ui| {
                if ui
                    .small_button("Clear")
                    .on_hover_text("Remove all items")
                    .clicked()
                {
                    app.playlist.clear();
                    app.ui.playlist_selected = None;
                }
            });
            ui.label(
                RichText::new(format!("{} items", app.playlist.len()))
                    .small()
                    .color(p.text_tertiary),
            );
        });
    });
    ui.add_space(space::XS);
    if app.playlist.is_empty() {
        empty_state(
            ui,
            p,
            Icon::List,
            "The playlist is empty",
            "Drop files here or use File ▸ Add to Playlist.",
        );
        return;
    }
    let current = app.playlist.current_index();
    let items: Vec<_> = app.playlist.items().to_vec();
    let mut play = None;
    let mut remove = None;
    let mut move_to: Option<(usize, usize)> = None;
    let row_h = 34.0;
    egui::ScrollArea::vertical().auto_shrink(false).show_rows(
        ui,
        row_h,
        items.len(),
        |ui, range| {
            for i in range {
                let it = &items[i];
                let is_cur = current == Some(i);
                let sel = app.ui.playlist_selected == Some(i);
                let (rect, resp) =
                    ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::click());
                resp.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::ListItem, true, sel, it.display_title())
                });
                let bg = if sel {
                    p.accent.gamma_multiply(0.25)
                } else if resp.hovered() {
                    if p.dark {
                        Color32::from_white_alpha(10)
                    } else {
                        Color32::from_black_alpha(8)
                    }
                } else {
                    Color32::TRANSPARENT
                };
                ui.painter()
                    .rect_filled(rect.shrink2(vec2(2.0, 1.0)), radius::CONTROL, bg);
                let painter = ui.painter_at(rect);
                let left = rect.left() + 10.0;
                if is_cur {
                    let icon = match app.p.state {
                        aether_core::PlaybackState::Playing => Some(Icon::Play),
                        aether_core::PlaybackState::Paused => Some(Icon::Pause),
                        _ => None,
                    };
                    if let Some(icon) = icon {
                        icons::paint(
                            &painter,
                            egui::Rect::from_center_size(
                                egui::pos2(left + 6.0, rect.center().y),
                                egui::Vec2::splat(12.0),
                            ),
                            icon,
                            p.accent,
                        );
                    }
                } else {
                    painter.text(
                        egui::pos2(left + 6.0, rect.center().y),
                        Align2::CENTER_CENTER,
                        (i + 1).to_string(),
                        egui::FontId::proportional(11.0),
                        p.text_tertiary,
                    );
                }
                let dur = it.duration.map(|d| d.clock()).unwrap_or_default();
                let dur_w = if dur.is_empty() { 0.0 } else { 48.0 };
                let title_rect = egui::Rect::from_min_max(
                    egui::pos2(left + 22.0, rect.top()),
                    egui::pos2(rect.right() - 10.0 - dur_w, rect.bottom()),
                );
                let color = if is_cur { p.accent } else { p.text };
                let galley = painter.layout(
                    it.display_title(),
                    egui::FontId::proportional(13.0),
                    color,
                    title_rect.width().max(10.0),
                );
                let mut job_galley = galley;
                if job_galley.rows.len() > 1 {
                    let mut job = egui::text::LayoutJob::simple_singleline(
                        it.display_title(),
                        egui::FontId::proportional(13.0),
                        color,
                    );
                    job.wrap =
                        egui::text::TextWrapping::truncate_at_width(title_rect.width().max(10.0));
                    job_galley = ui.fonts_mut(|f| f.layout_job(job));
                }
                painter.galley(
                    egui::pos2(
                        title_rect.left(),
                        rect.center().y - job_galley.size().y / 2.0,
                    ),
                    job_galley,
                    color,
                );
                if !dur.is_empty() {
                    painter.text(
                        egui::pos2(rect.right() - 10.0, rect.center().y),
                        Align2::RIGHT_CENTER,
                        dur,
                        egui::FontId::monospace(11.5),
                        p.text_tertiary,
                    );
                }
                if resp.clicked() {
                    app.ui.playlist_selected = Some(i);
                }
                if resp.double_clicked() {
                    play = Some(i);
                }
                let resp = resp.on_hover_text(it.source.location_for_display());
                resp.context_menu(|ui| {
                    if ui.button("Play").clicked() {
                        play = Some(i);
                        ui.close();
                    }
                    if ui
                        .add_enabled(i > 0, egui::Button::new("Move Up"))
                        .clicked()
                    {
                        move_to = Some((i, i - 1));
                        ui.close();
                    }
                    if ui
                        .add_enabled(i + 1 < items.len(), egui::Button::new("Move Down"))
                        .clicked()
                    {
                        move_to = Some((i, i + 1));
                        ui.close();
                    }
                    if ui.button("Copy Location").clicked() {
                        ui.ctx().copy_text(it.source.to_string());
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Remove from Playlist").clicked() {
                        remove = Some(i);
                        ui.close();
                    }
                });
            }
        },
    );
    // Keyboard editing of the selection (when no text field has focus).
    if !ui.ctx().egui_wants_keyboard_input()
        && let Some(sel) = app.ui.playlist_selected
        && ui.ctx().input(|i| i.key_pressed(egui::Key::Delete))
    {
        remove = Some(sel);
    }
    if let Some(i) = play {
        app.play_index(i);
    }
    if let Some((a, b)) = move_to {
        app.playlist.move_item(a, b);
        app.ui.playlist_selected = Some(b);
    }
    if let Some(i) = remove {
        let was_current = app.playlist.current_index() == Some(i);
        app.playlist.remove(i);
        app.ui.playlist_selected = None;
        if was_current {
            app.stop();
        }
    }
}

fn entry_row(
    app: &mut App,
    ui: &mut egui::Ui,
    p: &Palette,
    e: &Entry,
    show_folder_actions: bool,
) -> bool {
    let row_h = 44.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListItem, true, &e.title));
    if resp.hovered() {
        let bg = if p.dark {
            Color32::from_white_alpha(10)
        } else {
            Color32::from_black_alpha(8)
        };
        ui.painter()
            .rect_filled(rect.shrink2(vec2(2.0, 1.0)), radius::CONTROL, bg);
    }
    let painter = ui.painter_at(rect);
    let icon = match e.kind {
        Kind::Video => Icon::Film,
        Kind::Audio => Icon::Music,
        Kind::Other => Icon::Link,
    };
    icons::paint(
        &painter,
        egui::Rect::from_center_size(
            egui::pos2(rect.left() + 18.0, rect.center().y),
            egui::Vec2::splat(16.0),
        ),
        icon,
        p.text_secondary,
    );
    let x = rect.left() + 36.0;
    let w = (rect.right() - x - 10.0).max(10.0);
    let mut job = egui::text::LayoutJob::simple_singleline(
        e.title.clone(),
        egui::FontId::proportional(13.0),
        p.text,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(w);
    let g = ui.fonts_mut(|f| f.layout_job(job));
    painter.galley(egui::pos2(x, rect.top() + 6.0), g, p.text);
    let mut sub = Vec::new();
    if let Some(d) = e.duration {
        sub.push(d.clock());
    }
    if let Some(r) = e.resume {
        sub.push(format!("stopped at {}", r.clock()));
    }
    if e.source.is_network() {
        sub.push("stream".into());
    }
    painter.text(
        egui::pos2(x, rect.bottom() - 7.0),
        Align2::LEFT_BOTTOM,
        sub.join(" · "),
        egui::FontId::proportional(11.0),
        p.text_tertiary,
    );
    if let Some(f) = e.progress() {
        let bar = egui::Rect::from_min_size(egui::pos2(x, rect.bottom() - 3.0), vec2(w * f, 2.0));
        painter.rect_filled(bar, 1.0, p.accent);
    }
    let mut play = resp.double_clicked();
    let resp = resp.on_hover_text(e.source.location_for_display());
    resp.context_menu(|ui| {
        if ui.button("Play").clicked() {
            play = true;
            ui.close();
        }
        if ui.button("Add to Playlist").clicked() {
            app.play_entry(e.source.clone(), false);
            ui.close();
        }
        if ui.button("Copy Location").clicked() {
            ui.ctx().copy_text(e.source.to_string());
            ui.close();
        }
        if !show_folder_actions && ui.button("Remove from Recent").clicked() {
            let src = e.source.clone();
            app.library_do(|l| l.forget(&src));
            app.invalidate_library();
            ui.close();
        }
        if e.resume.is_some() && ui.button("Forget Position").clicked() {
            let src = e.source.clone();
            app.library_do(|l| l.set_resume(&src, None));
            app.invalidate_library();
            ui.close();
        }
    });
    play
}

fn library(app: &mut App, ui: &mut egui::Ui, p: &Palette) {
    if app.library.is_none() {
        empty_state(
            ui,
            p,
            Icon::Library,
            "Library unavailable",
            "The library database could not be opened.",
        );
        return;
    }
    let st = small_button(p);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let r = ui.add(
            egui::TextEdit::singleline(&mut app.ui.library_query)
                .hint_text("Search library")
                .desired_width(ui.available_width() - 64.0),
        );
        if r.changed() {
            app.ui.library_cache = None;
        }
        if icons::icon_button(ui, Icon::Plus, "Add Folder to Library", st).clicked() {
            app.file_dialog(DialogPurpose::LibraryFolder);
        }
        let busy = app.ui.scanning > 0;
        ui.add_enabled_ui(!busy, |ui| {
            if icons::icon_button(ui, Icon::Repeat, "Rescan Folders", st).clicked() {
                app.rescan_library();
            }
        });
    });
    ui.horizontal(|ui| {
        for (k, l) in [
            (None, "All"),
            (Some(Kind::Video), "Video"),
            (Some(Kind::Audio), "Music"),
        ] {
            if ui.selectable_label(app.ui.library_kind == k, l).clicked() {
                app.ui.library_kind = k;
                app.ui.library_cache = None;
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let before = app.ui.library_sort;
            egui::ComboBox::from_id_salt("lib-sort")
                .width(110.0)
                .selected_text(match app.ui.library_sort {
                    Sort::Title => "Title",
                    Sort::RecentlyAdded => "Date Added",
                    Sort::RecentlyPlayed => "Last Played",
                    Sort::Duration => "Duration",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut app.ui.library_sort, Sort::Title, "Title");
                    ui.selectable_value(
                        &mut app.ui.library_sort,
                        Sort::RecentlyAdded,
                        "Date Added",
                    );
                    ui.selectable_value(
                        &mut app.ui.library_sort,
                        Sort::RecentlyPlayed,
                        "Last Played",
                    );
                    ui.selectable_value(&mut app.ui.library_sort, Sort::Duration, "Duration");
                });
            if before != app.ui.library_sort {
                app.ui.library_cache = None;
            }
        });
    });
    if app.ui.scanning > 0 {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().size(12.0));
            ui.label(
                RichText::new("Scanning folders…")
                    .small()
                    .color(p.text_secondary),
            );
        });
    }
    let folders = app.library_folders().to_vec();
    if folders.is_empty() {
        empty_state(
            ui,
            p,
            Icon::Library,
            "Your library is empty",
            "Add a folder to browse your videos and music in one place.",
        );
        ui.vertical_centered(|ui| {
            if ui.button("Add Folder…").clicked() {
                app.file_dialog(DialogPurpose::LibraryFolder);
            }
        });
        return;
    }
    egui::CollapsingHeader::new(RichText::new(format!("Folders ({})", folders.len())).small())
        .id_salt("lib-folders")
        .show(ui, |ui| {
            for f in &folders {
                ui.horizontal(|ui| {
                    icons::inline(ui, Icon::Folder, 14.0, p.text_secondary);
                    ui.label(RichText::new(f.path.display().to_string()).small())
                        .on_hover_text(f.path.display().to_string());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("Remove").clicked() {
                            let id = f.id;
                            app.library_do(|l| l.remove_folder(id));
                            app.invalidate_library();
                        }
                    });
                });
            }
        });
    let entries = app.library_entries().to_vec();
    if entries.is_empty() {
        ui.add_space(space::L);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("No matching items").color(p.text_secondary))
        });
        return;
    }
    let mut play = None;
    egui::ScrollArea::vertical().auto_shrink(false).show_rows(
        ui,
        44.0,
        entries.len(),
        |ui, range| {
            for i in range {
                if entry_row(app, ui, p, &entries[i], true) {
                    play = Some(entries[i].source.clone());
                }
            }
        },
    );
    if let Some(src) = play {
        app.play_entry(src, true);
    }
}

fn recent(app: &mut App, ui: &mut egui::Ui, p: &Palette) {
    if !app.settings.privacy.keep_history {
        empty_state(
            ui,
            p,
            Icon::Clock,
            "History is off",
            "Turn on history in Settings ▸ Privacy.",
        );
        return;
    }
    let entries = app.recent_entries().to_vec();
    if entries.is_empty() {
        empty_state(
            ui,
            p,
            Icon::Clock,
            "Nothing played yet",
            "Media you play appears here.",
        );
        return;
    }
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.small_button("Clear…").clicked() {
                app.ui.confirm_clear_history = true;
            }
        });
    });
    let mut play = None;
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            for e in &entries {
                if entry_row(app, ui, p, e, false) {
                    play = Some(e.source.clone());
                }
            }
        });
    if let Some(src) = play {
        app.play_entry(src, true);
    }
}

fn empty_state(ui: &mut egui::Ui, p: &Palette, icon: Icon, title: &str, body: &str) {
    ui.add_space(space::XXL);
    ui.vertical_centered(|ui| {
        icons::inline(ui, icon, 36.0, p.text_tertiary);
        ui.add_space(space::S);
        ui.label(RichText::new(title).strong().color(p.text_secondary));
        ui.label(RichText::new(body).small().color(p.text_tertiary));
    });
    ui.add_space(space::L);
}

/// The start screen shown when nothing is loaded.
pub fn welcome(app: &mut App, ui: &mut egui::Ui, p: &Palette) {
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, 0.0, p.background);
    let width = rect.width().min(640.0);
    let resp = ui.interact(rect, Id::unique("welcome-bg"), Sense::click());
    resp.context_menu(|ui| crate::menus::context_menu(app, ui));
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(egui::Rect::from_center_size(
                rect.center(),
                vec2(width, rect.height()),
            ))
            .layout(Layout::top_down(Align::Center)),
        |ui| {
            let recent: Vec<Entry> = if app.settings.privacy.keep_history {
                app.recent_entries().iter().take(6).cloned().collect()
            } else {
                Vec::new()
            };
            let content_h = 230.0
                + if recent.is_empty() {
                    0.0
                } else {
                    40.0 + recent.len() as f32 * 44.0
                };
            ui.add_space(((rect.height() - content_h) / 2.0).max(space::XL));
            ui.label(
                RichText::new(aether_core::APP_NAME)
                    .size(theme::text::LARGE_TITLE)
                    .strong(),
            );
            ui.add_space(space::XS);
            ui.label(
                RichText::new("Drop a file anywhere, or choose what to play.")
                    .color(p.text_secondary),
            );
            ui.add_space(space::XL);
            ui.horizontal(|ui| {
                let total = 3.0 * 150.0 + 2.0 * space::M;
                ui.add_space(((ui.available_width() - total) / 2.0).max(0.0));
                ui.spacing_mut().item_spacing.x = space::M;
                for (icon, label, action) in [
                    (Icon::Film, "Open File", Action::OpenFile),
                    (Icon::Folder, "Open Folder", Action::OpenFolder),
                    (Icon::Link, "Open Stream", Action::OpenUrl),
                ] {
                    let shortcut = app
                        .keymap
                        .chords(action)
                        .first()
                        .map(|c| c.display())
                        .unwrap_or_default();
                    if card_button(ui, p, icon, label, &shortcut).clicked() {
                        app.perform(action);
                    }
                }
            });
            if !recent.is_empty() {
                ui.add_space(space::XL);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Continue Watching & Recent")
                            .strong()
                            .color(p.text_secondary),
                    );
                });
                Frame::new()
                    .fill(p.surface)
                    .corner_radius(radius::CARD)
                    .stroke(Stroke::new(1.0, p.separator))
                    .inner_margin(Margin::same(4))
                    .show(ui, |ui| {
                        ui.set_width(width - 8.0);
                        let mut play = None;
                        for e in &recent {
                            if entry_row(app, ui, p, e, false) {
                                play = Some(e.source.clone());
                            }
                        }
                        if let Some(src) = play {
                            app.play_entry(src, true);
                        }
                    });
                ui.label(
                    RichText::new("Double-click to play")
                        .small()
                        .color(p.text_tertiary),
                );
            }
        },
    );
}

fn card_button(
    ui: &mut egui::Ui,
    p: &Palette,
    icon: Icon,
    label: &str,
    shortcut: &str,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(150.0, 104.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let fill = if resp.is_pointer_button_down_on() {
        p.elevated.gamma_multiply(0.92)
    } else if resp.hovered() {
        p.elevated
    } else {
        p.surface
    };
    let stroke = if resp.has_focus() {
        Stroke::new(2.0, p.accent)
    } else {
        Stroke::new(1.0, p.separator)
    };
    let painter = ui.painter();
    painter.rect(rect, radius::CARD, fill, stroke, egui::StrokeKind::Inside);
    icons::paint(
        painter,
        egui::Rect::from_center_size(rect.center() - vec2(0.0, 18.0), egui::Vec2::splat(28.0)),
        icon,
        p.accent,
    );
    painter.text(
        rect.center() + vec2(0.0, 14.0),
        Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(13.5),
        p.text,
    );
    painter.text(
        rect.center() + vec2(0.0, 32.0),
        Align2::CENTER_CENTER,
        shortcut,
        egui::FontId::proportional(11.0),
        p.text_tertiary,
    );
    resp
}

/// Notifications in the bottom-right corner.
pub fn toasts(app: &mut App, ctx: &egui::Context, p: &Palette) {
    if app.ui.toasts.is_empty() {
        return;
    }
    let rect = ctx.content_rect();
    let mut run = None;
    let mut dismiss = None;
    egui::Area::new(Id::unique("toasts"))
        .order(Order::Tooltip)
        .pivot(Align2::RIGHT_BOTTOM)
        .fixed_pos(rect.right_bottom() - vec2(16.0, 110.0))
        .show(ctx, |ui| {
            ui.set_max_width(380.0);
            for t in app.ui.toasts.iter() {
                let color = match t.kind {
                    ToastKind::Info => p.accent,
                    ToastKind::Warning => p.warning,
                    ToastKind::Error => p.danger,
                };
                Frame::new()
                    .fill(p.elevated)
                    .stroke(Stroke::new(1.0, p.separator))
                    .corner_radius(radius::CARD)
                    .inner_margin(Margin::symmetric(12, 8))
                    .shadow(ctx.global_style().visuals.popup_shadow)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(4.0, 18.0), Sense::hover());
                            ui.painter().rect_filled(r, 2.0, color);
                            ui.add(egui::Label::new(RichText::new(&t.text).color(p.text)).wrap());
                            if let Some((label, a)) = &t.action
                                && ui.button(label).clicked()
                            {
                                run = Some((t.id, *a));
                            }
                            if icons::icon_button(ui, Icon::Close, "Dismiss", small_button(p))
                                .clicked()
                            {
                                dismiss = Some(t.id);
                            }
                        });
                    });
                ui.add_space(6.0);
            }
        });
    if let Some((id, a)) = run {
        app.ui.toasts.retain(|t| t.id != id);
        app.run_toast_action(a);
    }
    if let Some(id) = dismiss {
        app.ui.toasts.retain(|t| t.id != id);
    }
}
