//! Vector icons drawn with the egui painter (no bundled icon fonts or
//! third-party artwork), plus accessible icon buttons.
//!
//! Every icon is designed on a 24×24 grid and scaled to the target rect.

use eframe::egui::{
    self, Color32, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, Vec2, pos2, vec2,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Play,
    Pause,
    Previous,
    Next,
    SkipBack,
    SkipForward,
    VolumeOff,
    VolumeLow,
    VolumeHigh,
    FullscreenEnter,
    FullscreenExit,
    Sidebar,
    List,
    Subtitles,
    Audio,
    Settings,
    Repeat,
    RepeatOne,
    Shuffle,
    Plus,
    Folder,
    Link,
    Close,
    Library,
    Clock,
    Speed,
    Pin,
    Film,
    Music,
}

struct Grid {
    rect: Rect,
}

impl Grid {
    fn p(&self, x: f32, y: f32) -> Pos2 {
        pos2(
            self.rect.min.x + x / 24.0 * self.rect.width(),
            self.rect.min.y + y / 24.0 * self.rect.height(),
        )
    }
    fn s(&self, v: f32) -> f32 {
        v / 24.0 * self.rect.width()
    }
}

/// Paints `icon` inside `rect` (should be square).
pub fn paint(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let g = Grid { rect };
    let w = g.s(1.9).max(1.2);
    let st = Stroke::new(w, color);
    let line = |pts: &[(f32, f32)]| {
        painter.add(Shape::line(
            pts.iter().map(|&(x, y)| g.p(x, y)).collect(),
            st,
        ));
    };
    let fill = |pts: &[(f32, f32)]| {
        painter.add(Shape::convex_polygon(
            pts.iter().map(|&(x, y)| g.p(x, y)).collect(),
            color,
            Stroke::NONE,
        ));
    };
    let rrect = |x0: f32, y0: f32, x1: f32, y1: f32, r: f32| {
        painter.rect_stroke(
            Rect::from_min_max(g.p(x0, y0), g.p(x1, y1)),
            g.s(r),
            st,
            egui::StrokeKind::Middle,
        );
    };
    match icon {
        Icon::Play => fill(&[(7.0, 4.5), (20.0, 12.0), (7.0, 19.5)]),
        Icon::Pause => {
            painter.rect_filled(
                Rect::from_min_max(g.p(6.0, 5.0), g.p(10.0, 19.0)),
                g.s(1.2),
                color,
            );
            painter.rect_filled(
                Rect::from_min_max(g.p(14.0, 5.0), g.p(18.0, 19.0)),
                g.s(1.2),
                color,
            );
        }
        Icon::Previous => {
            painter.rect_filled(
                Rect::from_min_max(g.p(5.0, 6.0), g.p(7.5, 18.0)),
                g.s(0.8),
                color,
            );
            fill(&[(19.0, 6.0), (19.0, 18.0), (8.5, 12.0)]);
        }
        Icon::Next => {
            painter.rect_filled(
                Rect::from_min_max(g.p(16.5, 6.0), g.p(19.0, 18.0)),
                g.s(0.8),
                color,
            );
            fill(&[(5.0, 6.0), (15.5, 12.0), (5.0, 18.0)]);
        }
        Icon::SkipBack | Icon::SkipForward => {
            let back = icon == Icon::SkipBack;
            let c = g.p(12.0, 13.0);
            let r = g.s(7.5);
            let (a0, a1) = if back {
                (-2.2_f32, 2.9_f32)
            } else {
                (-0.94_f32, 5.35_f32)
            };
            let n = 28;
            let pts: Vec<Pos2> = (0..=n)
                .map(|i| {
                    let a = a0 + (a1 - a0) * i as f32 / n as f32;
                    let a = if back { a } else { std::f32::consts::PI - a };
                    c + vec2(a.cos(), a.sin()) * r
                })
                .collect();
            let tip = pts[0];
            painter.add(Shape::line(pts, st));
            let dir = if back { 1.0 } else { -1.0 };
            painter.add(Shape::convex_polygon(
                vec![
                    tip + vec2(dir * g.s(3.6), -g.s(0.2)),
                    tip + vec2(0.0, -g.s(3.2)),
                    tip + vec2(0.0, g.s(2.8)),
                ],
                color,
                Stroke::NONE,
            ));
        }
        Icon::VolumeOff | Icon::VolumeLow | Icon::VolumeHigh => {
            fill(&[(3.5, 9.0), (7.5, 9.0), (7.5, 15.0), (3.5, 15.0)]);
            fill(&[(7.0, 9.0), (12.5, 4.5), (12.5, 19.5), (7.0, 15.0)]);
            match icon {
                Icon::VolumeOff => {
                    line(&[(15.5, 9.0), (21.0, 15.0)]);
                    line(&[(21.0, 9.0), (15.5, 15.0)]);
                }
                _ => {
                    arc(painter, g.p(12.5, 12.0), g.s(4.0), -0.9, 0.9, st);
                    if icon == Icon::VolumeHigh {
                        arc(painter, g.p(12.5, 12.0), g.s(8.0), -0.95, 0.95, st);
                    }
                }
            }
        }
        Icon::FullscreenEnter => {
            line(&[(4.0, 9.0), (4.0, 4.0), (9.0, 4.0)]);
            line(&[(15.0, 4.0), (20.0, 4.0), (20.0, 9.0)]);
            line(&[(20.0, 15.0), (20.0, 20.0), (15.0, 20.0)]);
            line(&[(9.0, 20.0), (4.0, 20.0), (4.0, 15.0)]);
        }
        Icon::FullscreenExit => {
            line(&[(4.0, 9.0), (9.0, 9.0), (9.0, 4.0)]);
            line(&[(15.0, 4.0), (15.0, 9.0), (20.0, 9.0)]);
            line(&[(20.0, 15.0), (15.0, 15.0), (15.0, 20.0)]);
            line(&[(9.0, 20.0), (9.0, 15.0), (4.0, 15.0)]);
        }
        Icon::Sidebar => {
            rrect(3.5, 5.0, 20.5, 19.0, 2.5);
            line(&[(14.5, 5.0), (14.5, 19.0)]);
        }
        Icon::List => {
            for y in [7.0, 12.0, 17.0] {
                painter.circle_filled(g.p(5.0, y), g.s(1.3), color);
                line(&[(9.0, y), (20.0, y)]);
            }
        }
        Icon::Subtitles => {
            rrect(3.0, 5.0, 21.0, 19.0, 3.0);
            line(&[(6.5, 12.0), (10.5, 12.0)]);
            line(&[(13.0, 12.0), (17.5, 12.0)]);
            line(&[(6.5, 15.5), (13.5, 15.5)]);
        }
        Icon::Audio => {
            for (x, h) in [
                (5.0, 3.0),
                (8.5, 7.0),
                (12.0, 11.0),
                (15.5, 6.0),
                (19.0, 3.5),
            ] {
                line(&[(x, 12.0 - h / 2.0 - 1.0), (x, 12.0 + h / 2.0 + 1.0)]);
            }
        }
        Icon::Settings => {
            let c = g.p(12.0, 12.0);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::TAU / 8.0;
                let d = vec2(a.cos(), a.sin());
                painter.line_segment(
                    [c + d * g.s(6.5), c + d * g.s(9.2)],
                    Stroke::new(g.s(2.6), color),
                );
            }
            painter.circle_stroke(c, g.s(6.3), st);
            painter.circle_stroke(c, g.s(2.6), st);
        }
        Icon::Repeat | Icon::RepeatOne => {
            line(&[(5.0, 13.0), (5.0, 8.0), (17.5, 8.0)]);
            fill(&[(16.5, 4.8), (20.0, 8.0), (16.5, 11.2)]);
            line(&[(19.0, 11.0), (19.0, 16.0), (6.5, 16.0)]);
            fill(&[(7.5, 12.8), (4.0, 16.0), (7.5, 19.2)]);
            if icon == Icon::RepeatOne {
                painter.text(
                    g.p(12.0, 12.0),
                    egui::Align2::CENTER_CENTER,
                    "1",
                    egui::FontId::proportional(g.s(8.0)),
                    color,
                );
            }
        }
        Icon::Shuffle => {
            line(&[(4.0, 7.0), (8.0, 7.0), (15.0, 17.0), (18.0, 17.0)]);
            line(&[(4.0, 17.0), (8.0, 17.0), (15.0, 7.0), (18.0, 7.0)]);
            fill(&[(17.0, 4.0), (20.5, 7.0), (17.0, 10.0)]);
            fill(&[(17.0, 14.0), (20.5, 17.0), (17.0, 20.0)]);
        }
        Icon::Plus => {
            line(&[(12.0, 5.0), (12.0, 19.0)]);
            line(&[(5.0, 12.0), (19.0, 12.0)]);
        }
        Icon::Folder => {
            line(&[
                (3.5, 18.5),
                (3.5, 6.0),
                (9.0, 6.0),
                (11.0, 8.5),
                (20.5, 8.5),
                (20.5, 18.5),
                (3.5, 18.5),
            ]);
        }
        Icon::Link => {
            painter.add(Shape::line(
                rounded_capsule(g.p(8.5, 12.0), g.s(7.0), g.s(4.4), -0.785),
                Stroke::new(w, color),
            ));
            painter.add(Shape::line(
                rounded_capsule(g.p(15.5, 12.0), g.s(7.0), g.s(4.4), -0.785),
                Stroke::new(w, color),
            ));
        }
        Icon::Close => {
            line(&[(6.0, 6.0), (18.0, 18.0)]);
            line(&[(18.0, 6.0), (6.0, 18.0)]);
        }
        Icon::Library => {
            rrect(3.5, 4.0, 8.0, 20.0, 1.0);
            rrect(10.0, 4.0, 14.5, 20.0, 1.0);
            line(&[(16.5, 5.5), (20.5, 19.5)]);
        }
        Icon::Clock => {
            painter.circle_stroke(g.p(12.0, 12.0), g.s(8.8), st);
            line(&[(12.0, 7.0), (12.0, 12.0), (15.5, 14.0)]);
        }
        Icon::Speed => {
            arc(
                painter,
                g.p(12.0, 15.0),
                g.s(8.5),
                std::f32::consts::PI * 1.0,
                std::f32::consts::PI * 2.0,
                st,
            );
            line(&[(12.0, 15.0), (16.5, 9.5)]);
            painter.circle_filled(g.p(12.0, 15.0), g.s(1.6), color);
        }
        Icon::Pin => {
            line(&[(9.0, 4.0), (15.0, 4.0)]);
            line(&[
                (10.0, 4.0),
                (10.0, 10.0),
                (7.0, 14.0),
                (17.0, 14.0),
                (14.0, 10.0),
                (14.0, 4.0),
            ]);
            line(&[(12.0, 14.0), (12.0, 20.5)]);
        }
        Icon::Film => {
            rrect(4.0, 4.0, 20.0, 20.0, 2.0);
            line(&[(8.0, 4.0), (8.0, 20.0)]);
            line(&[(16.0, 4.0), (16.0, 20.0)]);
            line(&[(4.0, 12.0), (20.0, 12.0)]);
        }
        Icon::Music => {
            line(&[(9.0, 17.0), (9.0, 5.5), (19.0, 3.5), (19.0, 15.0)]);
            painter.circle_filled(g.p(6.8, 17.5), g.s(2.6), color);
            painter.circle_filled(g.p(16.8, 15.5), g.s(2.6), color);
        }
    }
}

fn arc(painter: &egui::Painter, c: Pos2, r: f32, a0: f32, a1: f32, st: Stroke) {
    let n = 20;
    let pts = (0..=n).map(|i| {
        let a = a0 + (a1 - a0) * i as f32 / n as f32;
        c + vec2(a.cos(), a.sin()) * r
    });
    painter.add(Shape::line(pts.collect(), st));
}

fn rounded_capsule(c: Pos2, len: f32, thick: f32, angle: f32) -> Vec<Pos2> {
    let r = thick / 2.0;
    let half = (len / 2.0 - r).max(0.0);
    let (dx, dy) = (angle.cos(), angle.sin());
    let axis = vec2(dx, dy);
    let n = 10;
    let mut pts = Vec::with_capacity(2 * n + 3);
    for (end, start_a) in [
        (half, -std::f32::consts::FRAC_PI_2),
        (-half, std::f32::consts::FRAC_PI_2),
    ] {
        let ec = c + axis * end;
        for i in 0..=n {
            let a = angle + start_a + std::f32::consts::PI * i as f32 / n as f32;
            pts.push(ec + vec2(a.cos(), a.sin()) * r);
        }
    }
    pts.push(pts[0]);
    pts
}

/// Visual style of an icon button.
#[derive(Debug, Clone, Copy)]
pub struct ButtonStyle {
    pub size: f32,
    pub icon_scale: f32,
    pub color: Color32,
    pub hover_bg: Color32,
    pub active: Option<Color32>,
}

/// A round, frameless icon button with an accessible label and tooltip.
pub fn icon_button(ui: &mut Ui, icon: Icon, label: &str, style: ButtonStyle) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(style.size), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if resp.hovered() || resp.has_focus() {
            painter.circle_filled(rect.center(), style.size / 2.0, style.hover_bg);
        }
        if resp.has_focus() {
            painter.circle_stroke(
                rect.center(),
                style.size / 2.0,
                ui.visuals().selection.stroke,
            );
        }
        let mut color = style.active.unwrap_or(style.color);
        if !ui.is_enabled() {
            color = color.gamma_multiply(0.4);
        }
        if resp.is_pointer_button_down_on() {
            color = color.gamma_multiply(0.75);
        }
        let s = style.size * style.icon_scale;
        paint(
            painter,
            Rect::from_center_size(rect.center(), Vec2::splat(s)),
            icon,
            color,
        );
    }
    resp.on_hover_text(label)
}

/// Paints an icon inline (for labels and list rows).
pub fn inline(ui: &mut Ui, icon: Icon, size: f32, color: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    if ui.is_rect_visible(rect) {
        paint(ui.painter(), rect, icon, color);
    }
    resp
}
