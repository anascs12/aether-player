//! The video surface and everything drawn over it: subtitles, the floating
//! control bar, seek bar, on-screen messages, buffering and statistics.

use crate::app::{App, DialogPurpose, format_speed};
use crate::icons::{self, ButtonStyle, Icon};
use crate::menus;
use crate::theme::{self, hud, radius, space};
use aether_core::player::{SeekMode, TrackKind};
use aether_core::time::{format_bitrate, format_bytes};
use aether_core::{MediaTime, PlaybackState};
use aether_engine::FrameUpdate;
use aether_renderer::geometry;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Frame, Id, Layout, Margin, Order, Pos2,
    Rect, Sense, Stroke, UiBuilder, Vec2, pos2, vec2,
};
use std::time::{Duration, Instant};

const HUD_BUTTON: ButtonStyle = ButtonStyle {
    size: 32.0,
    icon_scale: 0.62,
    color: hud::TEXT,
    hover_bg: hud::HOVER,
    active: None,
};

fn hud_button(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    size: f32,
    active: Option<Color32>,
) -> egui::Response {
    icons::icon_button(
        ui,
        icon,
        label,
        ButtonStyle {
            size,
            active,
            ..HUD_BUTTON
        },
    )
}

/// Draws the player area (video, overlays, controls) into `rect`.
pub fn player(app: &mut App, ui: &mut egui::Ui, upd: &FrameUpdate) {
    let rect = ui.max_rect();
    let ctx = ui.ctx().clone();
    let resp = ui.interact(rect, Id::unique("video-surface"), Sense::click());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, Color32::BLACK);
    let accent = theme::palette(&ctx, &app.settings.appearance).accent;

    let audio_only = app.p.info.as_ref().is_some_and(|i| i.is_audio_only());
    let mut video_rect = None;
    if audio_only {
        now_playing(app, ui, rect, upd);
    } else if let Some(frame) = &upd.frame {
        let rot = geometry::total_rotation(frame.rotation, &app.picture);
        let view = geometry::Rect {
            x: rect.min.x,
            y: rect.min.y,
            w: rect.width(),
            h: rect.height(),
        };
        let aspect = geometry::display_aspect(frame.display_aspect(), rot, &app.picture, view);
        let r = geometry::video_rect(view, aspect, app.picture.zoom);
        let er = Rect::from_min_size(pos2(r.x, r.y), vec2(r.w, r.h));
        painter.add(aether_renderer::paint_callback(
            er,
            frame.clone(),
            app.picture,
        ));
        video_rect = Some(er);
    }

    // Opening / buffering indicator.
    if app.p.state == PlaybackState::Opening || app.p.buffering.is_some() {
        let c = rect.center();
        let text = match app.p.buffering {
            Some(p) => format!("Buffering {p}%"),
            None => "Opening…".to_owned(),
        };
        egui::Area::new(Id::unique("busy"))
            .order(Order::Middle)
            .pivot(Align2::CENTER_CENTER)
            .fixed_pos(c)
            .interactable(false)
            .show(&ctx, |ui| {
                Frame::new()
                    .fill(hud::FILL)
                    .corner_radius(radius::CARD)
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(18.0).color(hud::TEXT));
                            ui.label(egui::RichText::new(text).color(hud::TEXT));
                        });
                    });
            });
    }

    let hud_visible = controls_visible(app, &resp);
    let fade = if theme::reduce_motion(&app.settings.appearance) {
        if hud_visible { 1.0 } else { 0.0 }
    } else {
        ctx.animate_bool_with_time(Id::unique("hud-fade"), hud_visible, 0.2)
    };
    if let Some(vr) = video_rect {
        // Keep subtitles readable: while the controls are showing, slide them
        // up so they sit just above the HUD instead of underneath it.
        let lift_to = app
            .ui
            .hud_top
            .filter(|_| fade > 0.0)
            .map(|top| (top - space::S, fade));
        subtitles(
            app,
            &painter,
            if vr.intersect(rect).is_positive() {
                vr
            } else {
                rect
            },
            lift_to,
        );
    }
    app.ui.pointer_over_hud = false;
    app.ui.hud_top = None;
    if fade > 0.0 && app.has_media() {
        controls(app, &ctx, rect, upd, fade, accent);
        if app.ui.fullscreen {
            title_bar(app, &ctx, rect, fade);
        }
    }
    if !hud_visible && resp.hovered() && app.p.state == PlaybackState::Playing {
        ctx.set_cursor_icon(egui::CursorIcon::None);
    }

    osd(app, &ctx, rect);
    if app.ui.show_stats && app.has_media() {
        stats(app, &ctx, rect);
    }

    // Mouse: double-click toggles full screen, wheel changes the volume.
    if resp.double_clicked() {
        app.toggle_fullscreen();
    }
    if resp.hovered() && !egui::Popup::is_any_open(&ctx) {
        let dy = ctx.input(|i| i.smooth_scroll_delta.y);
        if dy != 0.0 {
            app.set_volume(app.p.volume + dy / 1000.0);
            app.osd(format!("Volume {:.0}%", app.p.volume * 100.0));
        }
    }
    resp.context_menu(|ui| menus::context_menu(app, ui));
}

fn controls_visible(app: &App, video: &egui::Response) -> bool {
    let ctx = &video.ctx;
    let recent = app.ui.last_activity.elapsed() < app.autohide();
    let pointer_in = ctx
        .input(|i| i.pointer.hover_pos())
        .is_some_and(|p| video.rect.contains(p));
    app.p.state != PlaybackState::Playing
        || app.ui.scrub.is_some()
        || app.ui.pointer_over_hud
        || egui::Popup::is_any_open(ctx)
        || (recent && (pointer_in || !video.hovered()))
}

fn now_playing(app: &App, ui: &egui::Ui, rect: Rect, upd: &FrameUpdate) {
    let painter = ui.painter_at(rect);
    let side = (rect.height() * 0.5)
        .min(rect.width() * 0.6)
        .clamp(64.0, 360.0);
    let art = Rect::from_center_size(rect.center() - vec2(0.0, 36.0), Vec2::splat(side));
    painter.rect_filled(art, radius::CARD, Color32::from_rgb(0x2a, 0x2a, 0x2e));
    if let Some(frame) = &upd.frame {
        let a = frame.display_aspect().max(0.1) as f32;
        let r = if a >= 1.0 {
            Rect::from_center_size(art.center(), vec2(side, side / a))
        } else {
            Rect::from_center_size(art.center(), vec2(side * a, side))
        };
        painter.add(aether_renderer::paint_callback(
            r,
            frame.clone(),
            Default::default(),
        ));
    } else {
        icons::paint(
            &painter,
            Rect::from_center_size(art.center(), Vec2::splat(side * 0.4)),
            Icon::Music,
            hud::TEXT_DIM,
        );
    }
    let info = app.p.info.as_ref();
    let title = info
        .and_then(|i| i.tag("title"))
        .map(str::to_owned)
        .unwrap_or_else(|| {
            app.p
                .source
                .as_ref()
                .map(|s| s.display_name())
                .unwrap_or_default()
        });
    let sub: Vec<&str> = [
        info.and_then(|i| i.tag("artist")),
        info.and_then(|i| i.tag("album")),
    ]
    .into_iter()
    .flatten()
    .filter(|s| !s.trim().is_empty())
    .collect();
    let y = art.bottom() + 18.0;
    painter.text(
        pos2(rect.center().x, y),
        Align2::CENTER_TOP,
        title,
        FontId::proportional(20.0),
        hud::TEXT,
    );
    if !sub.is_empty() {
        painter.text(
            pos2(rect.center().x, y + 28.0),
            Align2::CENTER_TOP,
            sub.join(" — "),
            FontId::proportional(14.0),
            hud::TEXT_DIM,
        );
    }
}

/// Draws the current subtitle overlay inside `video`. `lift_to` is a screen
/// y-coordinate (with a 0–1 blend factor) that the bottom of the subtitles
/// should not cross, so they stay clear of the floating controls.
fn subtitles(app: &mut App, painter: &egui::Painter, video: Rect, lift_to: Option<(f32, f32)>) {
    let ctx = painter.ctx().clone();
    let ppp = ctx.pixels_per_point();
    let canvas = (
        (video.width() * ppp).round() as u32,
        (video.height() * ppp).round() as u32,
    );
    if canvas.0 < 16 || canvas.1 < 16 || app.p.subtitle.is_none() {
        return;
    }
    let Some(ov) = app.presenter.subtitles(canvas) else {
        return;
    };
    let (cw, ch) = (ov.canvas.0.max(1) as f32, ov.canvas.1.max(1) as f32);
    let (sx, sy) = (video.width() / cw, video.height() / ch);
    if !ov.rgba.is_empty() && ov.width > 0 && ov.height > 0 {
        let size = [ov.width as usize, ov.height as usize];
        if ov.rgba.len() < size[0] * size[1] * 4 {
            return;
        }
        let tex = match &mut app.ui.subtitle_tex {
            Some((g, t)) if *g == ov.generation => t.clone(),
            slot => {
                let img = egui::ColorImage::from_rgba_premultiplied(
                    size,
                    &ov.rgba[..size[0] * size[1] * 4],
                );
                let t = match slot.take() {
                    Some((_, mut t)) => {
                        t.set(img, egui::TextureOptions::LINEAR);
                        t
                    }
                    None => ctx.load_texture("subtitles", img, egui::TextureOptions::LINEAR),
                };
                *slot = Some((ov.generation, t.clone()));
                t
            }
        };
        let mut r = Rect::from_min_size(
            video.min + vec2(ov.x as f32 * sx, ov.y as f32 * sy),
            vec2(ov.width as f32 * sx, ov.height as f32 * sy),
        );
        if let Some((limit, blend)) = lift_to {
            let lift =
                ((r.bottom() - limit).max(0.0) * blend).min((r.top() - video.top()).max(0.0));
            r = r.translate(vec2(0.0, -lift));
        }
        painter.image(
            tex.id(),
            r,
            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else if !ov.text.is_empty() {
        // Plain-text fallback (no libass): white text with a dark outline.
        let st = &app.settings.subtitles;
        let size = (video.height() * 0.05 * st.font_scale.clamp(0.3, 4.0)).clamp(10.0, 96.0);
        let font = FontId::proportional(size);
        let text = ov.text.join("\n");
        let x = video.center().x;
        let mut y =
            video.bottom() - video.height() * (0.04 + (st.position / 100.0).clamp(0.0, 1.0) * 0.85);
        if let Some((limit, blend)) = lift_to {
            y -= (y - limit).max(0.0) * blend;
        }
        for (dx, dy) in [
            (-1.5, 0.0),
            (1.5, 0.0),
            (0.0, -1.5),
            (0.0, 1.5),
            (1.2, 1.2),
            (-1.2, -1.2),
        ] {
            painter.text(
                pos2(x + dx, y + dy),
                Align2::CENTER_BOTTOM,
                &text,
                font.clone(),
                Color32::BLACK,
            );
        }
        let c = st.text_color;
        painter.text(
            pos2(x, y),
            Align2::CENTER_BOTTOM,
            &text,
            font,
            Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), c.a()),
        );
    }
}

fn hud_frame() -> Frame {
    Frame::new()
        .fill(hud::FILL)
        .stroke(Stroke::new(1.0, hud::STROKE))
        .corner_radius(radius::HUD)
        .inner_margin(Margin::symmetric(14, 8))
        .shadow(egui::Shadow {
            offset: [0, 6],
            blur: 24,
            spread: 0,
            color: Color32::from_black_alpha(90),
        })
}

fn controls(
    app: &mut App,
    ctx: &egui::Context,
    area: Rect,
    upd: &FrameUpdate,
    fade: f32,
    accent: Color32,
) {
    let width = (area.width() - 32.0).clamp(280.0, 820.0);
    let compact = width < 520.0;
    let pos = app.ui.scrub.unwrap_or_else(|| {
        let p = upd
            .position
            .filter(|_| app.p.state == PlaybackState::Playing)
            .unwrap_or(app.p.position);
        match app.duration() {
            Some(d) => p.clamp_to(MediaTime::ZERO, d),
            None => p.max(MediaTime::ZERO),
        }
    });
    let r = egui::Area::new(Id::unique("hud"))
        .order(Order::Foreground)
        .pivot(Align2::CENTER_BOTTOM)
        .fixed_pos(pos2(area.center().x, area.bottom() - 16.0))
        .show(ctx, |ui| {
            ui.set_opacity(fade);
            hud_frame().show(ui, |ui| {
                ui.set_width(width - 28.0);
                ui.style_mut().visuals.override_text_color = Some(hud::TEXT);
                seek_row(app, ui, pos, accent);
                ui.add_space(2.0);
                button_row(app, ui, compact, accent);
            });
        });
    app.ui.hud_top = Some(r.response.rect.top());
    if r.response.contains_pointer() || r.response.hovered() {
        app.ui.pointer_over_hud = true;
    }
}

fn seek_row(app: &mut App, ui: &mut egui::Ui, pos: MediaTime, accent: Color32) {
    let dur = app.duration();
    let hours = dur.is_some_and(|d| d.as_secs_f64() >= 3600.0);
    let label_w = if hours { 64.0 } else { 46.0 };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let font = FontId::monospace(12.0);
        ui.add_sized(
            [label_w, 18.0],
            egui::Label::new(
                egui::RichText::new(pos.clock_with_hours(hours))
                    .font(font.clone())
                    .color(hud::TEXT),
            ),
        );
        let w = ui.available_width() - label_w - 10.0;
        seek_bar(app, ui, w.max(40.0), pos, accent);
        let right = match dur {
            Some(d) if app.settings.appearance.show_remaining_time => {
                format!(
                    "-{}",
                    (d - pos).max(MediaTime::ZERO).clock_with_hours(hours)
                )
            }
            Some(d) => d.clock_with_hours(hours),
            None if app.p.info.is_some() => "LIVE".to_owned(),
            None => String::new(),
        };
        let r = ui
            .add_sized(
                [label_w, 18.0],
                egui::Label::new(egui::RichText::new(right).font(font).color(hud::TEXT_DIM))
                    .sense(Sense::click()),
            )
            .on_hover_text("Toggle remaining time");
        if r.clicked() {
            app.settings.appearance.show_remaining_time ^= true;
            app.mark_settings_dirty();
        }
    });
}

fn seek_bar(app: &mut App, ui: &mut egui::Ui, width: f32, pos: MediaTime, accent: Color32) {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 18.0), Sense::click_and_drag());
    let dur = app.duration();
    let enabled = dur.is_some() && app.seekable();
    resp.widget_info(|| egui::WidgetInfo::slider(enabled, pos.as_secs_f64(), "Playback position"));
    let active = enabled && (resp.hovered() || resp.dragged());
    let th = if active { 6.0 } else { 4.0 };
    let track = Rect::from_center_size(rect.center(), vec2(rect.width(), th));
    let p = ui.painter();
    let cr = CornerRadius::same((th / 2.0) as u8);
    p.rect_filled(track, cr, hud::TRACK);
    let Some(d) = dur else { return };
    let ds = d.as_secs_f64().max(1e-3);
    let x_of =
        |t: MediaTime| track.left() + (t.as_secs_f64() / ds).clamp(0.0, 1.0) as f32 * track.width();
    let t_of = |x: f32| {
        MediaTime::from_secs_f64(((x - track.left()) / track.width()).clamp(0.0, 1.0) as f64 * ds)
    };
    if let Some(b) = app.p.buffered {
        p.rect_filled(
            Rect::from_min_max(track.min, pos2(x_of(b), track.max.y)),
            cr,
            hud::BUFFERED,
        );
    }
    p.rect_filled(
        Rect::from_min_max(track.min, pos2(x_of(pos), track.max.y)),
        cr,
        accent,
    );
    match app.p.ab {
        (Some(a), Some(b)) => {
            let r = Rect::from_min_max(
                pos2(x_of(a), track.min.y - 3.0),
                pos2(x_of(b), track.max.y + 3.0),
            );
            p.rect_stroke(
                r,
                2.0,
                Stroke::new(1.5, Color32::from_rgb(0xff, 0xd6, 0x0a)),
                egui::StrokeKind::Middle,
            );
        }
        (Some(a), None) => {
            let x = x_of(a);
            p.line_segment(
                [pos2(x, track.min.y - 4.0), pos2(x, track.max.y + 4.0)],
                Stroke::new(2.0, Color32::from_rgb(0xff, 0xd6, 0x0a)),
            );
        }
        _ => {}
    }
    for c in app.chapters().iter().skip(1) {
        let x = x_of(c.start);
        p.line_segment(
            [pos2(x, track.min.y), pos2(x, track.max.y)],
            Stroke::new(2.0, Color32::from_black_alpha(200)),
        );
    }
    if active {
        p.circle_filled(pos2(x_of(pos), track.center().y), 7.0, Color32::WHITE);
    }
    if !enabled {
        return;
    }
    if let Some(hp) = resp.hover_pos() {
        let t = t_of(hp.x);
        let chapter = app
            .chapter_index_at(t)
            .and_then(|i| app.chapters().get(i))
            .map(|c| c.title.clone());
        let text = match chapter.filter(|c| !c.is_empty()) {
            Some(c) => format!("{}  ·  {c}", t.clock_with_hours(ds >= 3600.0)),
            None => t.clock_with_hours(ds >= 3600.0),
        };
        let tp = ui
            .ctx()
            .layer_painter(egui::LayerId::new(Order::Tooltip, Id::unique("seek-tip")));
        let galley = tp.layout_no_wrap(text, FontId::proportional(12.0), hud::TEXT);
        let size = galley.size() + vec2(14.0, 8.0);
        let x =
            hp.x.clamp(rect.left() + size.x / 2.0, rect.right() - size.x / 2.0);
        let bubble = Rect::from_center_size(pos2(x, rect.top() - 6.0 - size.y / 2.0), size);
        tp.rect_filled(bubble, 6.0, hud::FILL_STRONG);
        tp.galley(bubble.min + vec2(7.0, 4.0), galley, hud::TEXT);
    }
    if resp.dragged()
        && let Some(pp) = resp.interact_pointer_pos()
    {
        let t = t_of(pp.x);
        app.ui.scrub = Some(t);
        let due = app
            .ui
            .last_scrub_seek
            .is_none_or(|i| i.elapsed() >= Duration::from_millis(120));
        if due {
            app.ui.last_scrub_seek = Some(Instant::now());
            app.seek_to(t, SeekMode::Keyframe);
        }
    }
    if (resp.drag_stopped() || resp.clicked())
        && let Some(pp) = resp.interact_pointer_pos()
    {
        let t = t_of(pp.x);
        app.ui.scrub = None;
        app.ui.last_scrub_seek = None;
        app.seek_to(t, app.seek_mode());
    }
    if resp.drag_stopped() {
        app.ui.scrub = None;
    }
}

fn hud_slider(
    ui: &mut egui::Ui,
    value: f32,
    max: f32,
    width: f32,
    label: &str,
    accent: Color32,
) -> Option<f32> {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 20.0), Sense::click_and_drag());
    resp.widget_info(|| egui::WidgetInfo::slider(true, f64::from(value), label));
    let track = Rect::from_center_size(rect.center(), vec2(rect.width() - 8.0, 4.0));
    let p = ui.painter();
    p.rect_filled(track, 2.0, hud::TRACK);
    let f = (value / max).clamp(0.0, 1.0);
    let x = track.left() + f * track.width();
    p.rect_filled(
        Rect::from_min_max(track.min, pos2(x, track.max.y)),
        2.0,
        accent,
    );
    if value > 1.0 {
        let x1 = track.left() + (1.0 / max) * track.width();
        p.line_segment(
            [pos2(x1, track.min.y - 3.0), pos2(x1, track.max.y + 3.0)],
            Stroke::new(1.0, hud::TEXT_DIM),
        );
    }
    p.circle_filled(
        pos2(x, track.center().y),
        if resp.hovered() || resp.dragged() {
            6.5
        } else {
            5.0
        },
        hud::TEXT,
    );
    let resp = resp.on_hover_text(format!("{label}: {:.0}%", value * 100.0));
    if (resp.dragged() || resp.clicked())
        && let Some(pp) = resp.interact_pointer_pos()
    {
        return Some(((pp.x - track.left()) / track.width()).clamp(0.0, 1.0) * max);
    }
    None
}

fn button_row(app: &mut App, ui: &mut egui::Ui, compact: bool, accent: Color32) {
    let row_h = 40.0;
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::hover());
    let side_w = (row.width() - 200.0) / 2.0;
    let left = Rect::from_min_size(row.min, vec2(side_w, row_h));
    let center = Rect::from_min_size(pos2(row.min.x + side_w, row.min.y), vec2(200.0, row_h));
    let right = Rect::from_min_size(pos2(row.max.x - side_w, row.min.y), vec2(side_w, row_h));

    ui.scope_builder(
        UiBuilder::new()
            .max_rect(left)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let icon = if app.p.muted || app.p.volume <= 0.0 {
                Icon::VolumeOff
            } else if app.p.volume < 0.5 {
                Icon::VolumeLow
            } else {
                Icon::VolumeHigh
            };
            if hud_button(
                ui,
                icon,
                if app.p.muted { "Unmute" } else { "Mute" },
                32.0,
                None,
            )
            .clicked()
            {
                app.set_muted(!app.p.muted);
            }
            if !compact {
                let shown = if app.p.muted { 0.0 } else { app.p.volume };
                if let Some(v) = hud_slider(ui, shown, 1.5, 96.0, "Volume", accent) {
                    app.set_volume(v);
                }
            }
            if (app.p.speed - 1.0).abs() > 1e-6 {
                let r = ui.add(
                    egui::Button::new(
                        egui::RichText::new(format_speed(app.p.speed))
                            .color(hud::TEXT)
                            .size(12.0),
                    )
                    .fill(hud::HOVER)
                    .corner_radius(8),
                );
                if r.on_hover_text("Playback speed (click to reset)").clicked() {
                    app.set_speed(1.0);
                }
            }
        },
    );

    ui.scope_builder(
        UiBuilder::new()
            .max_rect(center)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let has_prev = app.playlist.len() > 1 || app.p.position > MediaTime::from_millis(5000);
            let seek_s = i64::from(app.settings.playback.seek_step_large_s.max(1));
            ui.add_enabled_ui(has_prev, |ui| {
                if hud_button(ui, Icon::Previous, "Previous", 32.0, None).clicked() {
                    app.previous_item();
                }
            });
            ui.add_enabled_ui(app.seekable(), |ui| {
                if hud_button(
                    ui,
                    Icon::SkipBack,
                    &format!("Back {seek_s} seconds"),
                    32.0,
                    None,
                )
                .clicked()
                {
                    app.seek_by(-seek_s);
                }
            });
            let playing = app.p.state == PlaybackState::Playing;
            let r = icons::icon_button(
                ui,
                if playing { Icon::Pause } else { Icon::Play },
                if playing { "Pause" } else { "Play" },
                ButtonStyle {
                    size: 44.0,
                    icon_scale: 0.6,
                    ..HUD_BUTTON
                },
            );
            if r.clicked() {
                app.toggle_play();
            }
            ui.add_enabled_ui(app.seekable(), |ui| {
                if hud_button(
                    ui,
                    Icon::SkipForward,
                    &format!("Forward {seek_s} seconds"),
                    32.0,
                    None,
                )
                .clicked()
                {
                    app.seek_by(seek_s);
                }
            });
            ui.add_enabled_ui(app.playlist.peek_next(false).is_some(), |ui| {
                if hud_button(ui, Icon::Next, "Next", 32.0, None).clicked() {
                    app.next_item();
                }
            });
        },
    );

    ui.scope_builder(
        UiBuilder::new()
            .max_rect(right)
            .layout(Layout::right_to_left(Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let fs = app.ui.fullscreen;
            if hud_button(
                ui,
                if fs {
                    Icon::FullscreenExit
                } else {
                    Icon::FullscreenEnter
                },
                if fs {
                    "Exit Full Screen"
                } else {
                    "Full Screen"
                },
                32.0,
                None,
            )
            .clicked()
            {
                app.toggle_fullscreen();
            }
            if !compact {
                let on = app.ui.show_sidebar;
                if hud_button(ui, Icon::List, "Playlist", 32.0, on.then_some(accent)).clicked() {
                    app.perform(aether_core::keymap::Action::TogglePlaylist);
                }
            }
            let r = hud_button(ui, Icon::Speed, "Speed and Loop", 32.0, None);
            egui::Popup::menu(&r).show(|ui| menus::speed_menu(app, ui));
            let has_audio = !app.tracks(TrackKind::Audio).is_empty();
            if has_audio {
                let r = hud_button(ui, Icon::Audio, "Audio Track", 32.0, None);
                egui::Popup::menu(&r).show(|ui| menus::audio_tracks(app, ui));
            }
            if !app.p.info.as_ref().is_some_and(|i| i.is_audio_only()) {
                let active = app.p.subtitle.is_some().then_some(accent);
                let r = hud_button(ui, Icon::Subtitles, "Subtitles", 32.0, active);
                egui::Popup::menu(&r).show(|ui| menus::subtitle_tracks(app, ui));
            }
        },
    );
}

fn title_bar(app: &App, ctx: &egui::Context, area: Rect, fade: f32) {
    let Some(info) = &app.p.info else { return };
    let title = crate::app::media_title(info, app.p.source.as_ref());
    egui::Area::new(Id::unique("fs-title"))
        .order(Order::Foreground)
        .pivot(Align2::CENTER_TOP)
        .fixed_pos(pos2(area.center().x, area.top() + 16.0))
        .interactable(false)
        .show(ctx, |ui| {
            ui.set_opacity(fade);
            hud_frame().show(ui, |ui| {
                ui.label(egui::RichText::new(title).color(hud::TEXT).size(14.0));
            });
        });
}

fn osd(app: &App, ctx: &egui::Context, area: Rect) {
    let Some((text, _)) = &app.ui.osd else { return };
    egui::Area::new(Id::unique("osd"))
        .order(Order::Foreground)
        .fixed_pos(area.min + vec2(20.0, 20.0))
        .interactable(false)
        .show(ctx, |ui| {
            Frame::new()
                .fill(hud::FILL)
                .corner_radius(radius::CARD)
                .inner_margin(Margin::symmetric(12, 6))
                .show(ui, |ui| {
                    ui.label(egui::RichText::new(text).color(hud::TEXT).size(15.0));
                });
        });
}

fn stats(app: &App, ctx: &egui::Context, area: Rect) {
    let mut rows: Vec<(String, String)> = Vec::new();
    if let Some(info) = &app.p.info {
        if let Some((w, h)) = info.video_size {
            rows.push(("Resolution".into(), format!("{w}×{h}")));
        }
        for t in &info.tracks {
            if Some(t.id) == app.p.audio && t.kind == TrackKind::Audio
                || t.kind == TrackKind::Video && !t.codec.is_empty()
            {
                let k = if t.kind == TrackKind::Video {
                    "Video"
                } else {
                    "Audio"
                };
                rows.push((
                    k.into(),
                    format!("{} {}", t.codec, t.details).trim().to_owned(),
                ));
            }
        }
        rows.push(("Container".into(), info.container.clone()));
    }
    rows.push((
        "Decoder".into(),
        app.p
            .hw
            .clone()
            .map_or_else(|| "software".into(), |h| format!("hardware ({h})")),
    ));
    if let Some(s) = &app.p.stats {
        rows.push(("Decode rate".into(), format!("{:.1} fps", s.decode_fps)));
        rows.push((
            "Frames".into(),
            format!("{} shown, {} dropped", s.frames_presented, s.frames_dropped),
        ));
        rows.push(("A/V offset".into(), format!("{:+.1} ms", s.av_offset_ms)));
        rows.push((
            "Audio buffer".into(),
            format!(
                "{:.0} ms · {} underruns",
                s.audio_buffer_ms, s.audio_underruns
            ),
        ));
        rows.push((
            "Queues".into(),
            format!(
                "{} frames · {}",
                s.video_queue,
                format_bytes(s.packet_queue_bytes as u64)
            ),
        ));
        if s.input_bitrate > 0 {
            rows.push(("Input".into(), format_bitrate(s.input_bitrate)));
        }
    }
    rows.push(("Speed".into(), format_speed(app.p.speed)));
    egui::Area::new(Id::unique("stats"))
        .order(Order::Foreground)
        .pivot(Align2::RIGHT_TOP)
        .fixed_pos(pos2(area.right() - 16.0, area.top() + 16.0))
        .interactable(false)
        .show(ctx, |ui| {
            Frame::new()
                .fill(hud::FILL_STRONG)
                .corner_radius(radius::CARD)
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    egui::Grid::new("stats-grid")
                        .num_columns(2)
                        .spacing([14.0, 3.0])
                        .show(ui, |ui| {
                            for (k, v) in rows {
                                ui.label(egui::RichText::new(k).color(hud::TEXT_DIM).size(12.0));
                                ui.label(
                                    egui::RichText::new(v)
                                        .color(hud::TEXT)
                                        .monospace()
                                        .size(12.0),
                                );
                                ui.end_row();
                            }
                        });
                });
        });
}

/// Full-window hint while files are dragged over the window.
pub fn drop_overlay(ctx: &egui::Context, accent: Color32) {
    let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
    if !hovering {
        return;
    }
    let rect = ctx.content_rect();
    let p = ctx.layer_painter(egui::LayerId::new(Order::Foreground, Id::unique("drop")));
    p.rect_filled(rect, 0.0, Color32::from_black_alpha(150));
    let inner = rect.shrink(24.0);
    p.rect_stroke(
        inner,
        radius::HUD,
        Stroke::new(2.5, accent),
        egui::StrokeKind::Inside,
    );
    p.text(
        inner.center(),
        Align2::CENTER_CENTER,
        "Drop to play",
        FontId::proportional(26.0),
        Color32::WHITE,
    );
    p.text(
        inner.center() + vec2(0.0, 32.0),
        Align2::CENTER_CENTER,
        "Hold Shift to add to the playlist · subtitle files attach to the current video",
        FontId::proportional(13.0),
        Color32::from_gray(210),
    );
}

/// Opens the subtitle file dialog (used by menus and the welcome screen).
pub fn add_subtitle(app: &mut App) {
    app.file_dialog(DialogPurpose::Subtitle);
}
