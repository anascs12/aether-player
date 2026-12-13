//! Design tokens and egui theming.
//!
//! The tokens (spacing, radii, colours, type sizes) are the single source
//! of truth documented in `docs/DESIGN_SYSTEM.md`. Window chrome follows
//! the light/dark preference; the floating video controls always use the
//! dark "HUD" palette because they sit on top of video.

use aether_core::settings::{Accent, Appearance, Theme as ThemePref, Toggle3};
use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Margin, Shadow, Stroke, TextStyle, Theme,
    ThemePreference, Visuals,
};

/// Spacing scale (points).
pub mod space {
    pub const XS: f32 = 4.0;
    pub const S: f32 = 8.0;
    pub const M: f32 = 12.0;
    pub const L: f32 = 16.0;
    pub const XL: f32 = 24.0;
    pub const XXL: f32 = 40.0;
}

/// Corner radii (points).
pub mod radius {
    pub const CONTROL: u8 = 6;
    pub const CARD: u8 = 10;
    pub const HUD: u8 = 16;
    pub const WINDOW: u8 = 12;
}

/// Type scale (points).
pub mod text {
    pub const CAPTION: f32 = 11.0;
    pub const BODY: f32 = 13.5;
    pub const TITLE: f32 = 17.0;
    pub const LARGE_TITLE: f32 = 28.0;
    pub const MONO: f32 = 12.5;
}

/// Semantic colours for one appearance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub background: Color32,
    pub surface: Color32,
    pub elevated: Color32,
    pub separator: Color32,
    pub text: Color32,
    pub text_secondary: Color32,
    pub text_tertiary: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub danger: Color32,
    pub warning: Color32,
    pub success: Color32,
}

impl Palette {
    pub fn new(dark: bool, accent: Accent, high_contrast: bool) -> Self {
        let mut p = if dark {
            Self {
                dark,
                background: Color32::from_rgb(0x1c, 0x1c, 0x1e),
                surface: Color32::from_rgb(0x24, 0x24, 0x27),
                elevated: Color32::from_rgb(0x2c, 0x2c, 0x2f),
                separator: Color32::from_white_alpha(26),
                text: Color32::from_rgb(0xf2, 0xf2, 0xf4),
                text_secondary: Color32::from_rgb(0xa8, 0xa8, 0xae),
                text_tertiary: Color32::from_rgb(0x78, 0x78, 0x7e),
                accent: accent_color(accent, true),
                on_accent: Color32::WHITE,
                danger: Color32::from_rgb(0xff, 0x45, 0x3a),
                warning: Color32::from_rgb(0xff, 0x9f, 0x0a),
                success: Color32::from_rgb(0x30, 0xd1, 0x58),
            }
        } else {
            Self {
                dark,
                background: Color32::from_rgb(0xf3, 0xf3, 0xf5),
                surface: Color32::from_rgb(0xfb, 0xfb, 0xfc),
                elevated: Color32::WHITE,
                separator: Color32::from_black_alpha(28),
                text: Color32::from_rgb(0x1d, 0x1d, 0x1f),
                text_secondary: Color32::from_rgb(0x5f, 0x5f, 0x66),
                text_tertiary: Color32::from_rgb(0x8a, 0x8a, 0x90),
                accent: accent_color(accent, false),
                on_accent: Color32::WHITE,
                danger: Color32::from_rgb(0xd7, 0x00, 0x15),
                warning: Color32::from_rgb(0xc9, 0x34, 0x00),
                success: Color32::from_rgb(0x24, 0x8a, 0x3d),
            }
        };
        if high_contrast {
            p.separator = if dark {
                Color32::from_white_alpha(90)
            } else {
                Color32::from_black_alpha(110)
            };
            p.text = if dark { Color32::WHITE } else { Color32::BLACK };
            p.text_secondary = if dark {
                Color32::from_gray(220)
            } else {
                Color32::from_gray(40)
            };
            p.text_tertiary = if dark {
                Color32::from_gray(190)
            } else {
                Color32::from_gray(70)
            };
        }
        if matches!(
            accent,
            Accent::Yellow | Accent::Orange | Accent::Green | Accent::Graphite
        ) && dark
        {
            p.on_accent = Color32::BLACK;
        }
        p
    }
}

/// The always-dark palette of controls drawn over video.
pub mod hud {
    use eframe::egui::Color32;
    pub const FILL: Color32 = Color32::from_rgba_premultiplied(18, 18, 20, 200);
    pub const FILL_STRONG: Color32 = Color32::from_rgba_premultiplied(14, 14, 16, 232);
    pub const STROKE: Color32 = Color32::from_rgba_premultiplied(40, 40, 42, 40);
    pub const TEXT: Color32 = Color32::from_rgb(0xf5, 0xf5, 0xf7);
    pub const TEXT_DIM: Color32 = Color32::from_rgb(0xb8, 0xb8, 0xbe);
    pub const TRACK: Color32 = Color32::from_rgba_premultiplied(70, 70, 72, 110);
    pub const BUFFERED: Color32 = Color32::from_rgba_premultiplied(120, 120, 124, 150);
    pub const HOVER: Color32 = Color32::from_rgba_premultiplied(40, 40, 42, 40);
}

pub fn accent_color(accent: Accent, dark: bool) -> Color32 {
    let (d, l) = match accent {
        Accent::Blue => ((0x0a, 0x84, 0xff), (0x00, 0x6e, 0xdb)),
        Accent::Purple => ((0xbf, 0x5a, 0xf2), (0x8e, 0x3c, 0xc4)),
        Accent::Pink => ((0xff, 0x37, 0x5f), (0xd3, 0x1e, 0x4b)),
        Accent::Red => ((0xff, 0x45, 0x3a), (0xd7, 0x00, 0x15)),
        Accent::Orange => ((0xff, 0x9f, 0x0a), (0xc9, 0x5a, 0x00)),
        Accent::Yellow => ((0xff, 0xd6, 0x0a), (0x9e, 0x7a, 0x00)),
        Accent::Green => ((0x30, 0xd1, 0x58), (0x24, 0x8a, 0x3d)),
        Accent::Graphite => ((0x98, 0x98, 0x9d), (0x6e, 0x6e, 0x73)),
    };
    let (r, g, b) = if dark { d } else { l };
    Color32::from_rgb(r, g, b)
}

pub fn accent_name(a: Accent) -> &'static str {
    match a {
        Accent::Blue => "Blue",
        Accent::Purple => "Purple",
        Accent::Pink => "Pink",
        Accent::Red => "Red",
        Accent::Orange => "Orange",
        Accent::Yellow => "Yellow",
        Accent::Green => "Green",
        Accent::Graphite => "Graphite",
    }
}

/// Whether animations should be skipped.
pub fn reduce_motion(a: &Appearance) -> bool {
    match a.reduce_motion {
        Toggle3::On => true,
        Toggle3::Off => false,
        // There is no portable way to read the OS preference through
        // winit; honour an environment override, otherwise animate.
        Toggle3::System => std::env::var_os("AETHER_REDUCE_MOTION").is_some(),
    }
}

fn visuals(p: &Palette) -> Visuals {
    let mut v = if p.dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    v.panel_fill = p.background;
    v.window_fill = p.elevated;
    v.faint_bg_color = p.surface;
    v.extreme_bg_color = if p.dark {
        Color32::from_rgb(0x16, 0x16, 0x18)
    } else {
        Color32::WHITE
    };
    v.text_edit_bg_color = Some(if p.dark {
        Color32::from_rgb(0x1a, 0x1a, 0x1c)
    } else {
        Color32::WHITE
    });
    v.override_text_color = Some(p.text);
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.warning;
    v.error_fg_color = p.danger;
    v.selection.bg_fill = p.accent.gamma_multiply(if p.dark { 0.55 } else { 0.35 });
    v.selection.stroke = Stroke::new(1.0, p.text);
    v.window_corner_radius = CornerRadius::same(radius::WINDOW);
    v.menu_corner_radius = CornerRadius::same(radius::CARD);
    v.window_stroke = Stroke::new(1.0, p.separator);
    let shadow_alpha = if p.dark { 110 } else { 40 };
    v.window_shadow = Shadow {
        offset: [0, 8],
        blur: 28,
        spread: 0,
        color: Color32::from_black_alpha(shadow_alpha),
    };
    v.popup_shadow = Shadow {
        offset: [0, 4],
        blur: 16,
        spread: 0,
        color: Color32::from_black_alpha(shadow_alpha),
    };
    v.grid.striped = true;
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;
    v.indent_has_left_vline = false;

    let r = CornerRadius::same(radius::CONTROL);
    let w = &mut v.widgets;
    let (rest, hover, press) = if p.dark {
        (
            Color32::from_rgb(0x3a, 0x3a, 0x3d),
            Color32::from_rgb(0x46, 0x46, 0x4a),
            Color32::from_rgb(0x52, 0x52, 0x57),
        )
    } else {
        (
            Color32::from_rgb(0xe6, 0xe6, 0xea),
            Color32::from_rgb(0xdc, 0xdc, 0xe1),
            Color32::from_rgb(0xcf, 0xcf, 0xd5),
        )
    };
    w.noninteractive.bg_fill = p.surface;
    w.noninteractive.weak_bg_fill = p.surface;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.separator);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text_secondary);
    w.noninteractive.corner_radius = r;
    for (wv, fill) in [
        (&mut w.inactive, rest),
        (&mut w.hovered, hover),
        (&mut w.active, press),
        (&mut w.open, hover),
    ] {
        wv.bg_fill = fill;
        wv.weak_bg_fill = fill;
        wv.corner_radius = r;
        wv.fg_stroke = Stroke::new(1.5, p.text);
        wv.bg_stroke = Stroke::NONE;
        wv.expansion = 0.0;
    }
    w.inactive.bg_fill = if p.dark {
        Color32::from_rgb(0x48, 0x48, 0x4c)
    } else {
        Color32::from_rgb(0xd2, 0xd2, 0xd8)
    };
    w.hovered.bg_stroke = Stroke::new(1.0, p.separator);
    w.active.bg_stroke = Stroke::new(1.0, p.accent);
    v
}

fn style(base: &egui::Style, p: &Palette, reduce: bool) -> egui::Style {
    let mut s = base.clone();
    s.visuals = visuals(p);
    s.text_styles = [
        (
            TextStyle::Small,
            FontId::new(text::CAPTION, FontFamily::Proportional),
        ),
        (
            TextStyle::Body,
            FontId::new(text::BODY, FontFamily::Proportional),
        ),
        (
            TextStyle::Button,
            FontId::new(text::BODY, FontFamily::Proportional),
        ),
        (
            TextStyle::Heading,
            FontId::new(text::TITLE, FontFamily::Proportional),
        ),
        (
            TextStyle::Monospace,
            FontId::new(text::MONO, FontFamily::Monospace),
        ),
    ]
    .into();
    s.spacing.item_spacing = egui::vec2(space::S, 6.0);
    s.spacing.button_padding = egui::vec2(10.0, 4.0);
    s.spacing.interact_size.y = 24.0;
    s.spacing.window_margin = Margin::same(space::L as i8);
    s.spacing.menu_margin = Margin::same(6);
    s.spacing.slider_width = 160.0;
    s.spacing.combo_width = 160.0;
    s.animation_time = if reduce { 0.0 } else { 0.12 };
    s
}

/// Applies the appearance settings to the egui context.
pub fn apply(ctx: &egui::Context, a: &Appearance) {
    let reduce = reduce_motion(a);
    for theme in [Theme::Dark, Theme::Light] {
        let p = Palette::new(theme == Theme::Dark, a.accent, a.high_contrast);
        let st = style(&ctx.style_of(theme), &p, reduce);
        ctx.set_style_of(theme, st);
    }
    ctx.set_theme(match a.theme {
        ThemePref::System => ThemePreference::System,
        ThemePref::Light => ThemePreference::Light,
        ThemePref::Dark => ThemePreference::Dark,
    });
    let scale = if a.ui_scale.is_finite() {
        a.ui_scale.clamp(0.75, 2.0)
    } else {
        1.0
    };
    ctx.set_zoom_factor(scale);
}

/// The palette currently in effect.
pub fn palette(ctx: &egui::Context, a: &Appearance) -> Palette {
    Palette::new(ctx.theme() == Theme::Dark, a.accent, a.high_contrast)
}

/// WCAG 2.x contrast ratio between two opaque colours.
pub fn contrast_ratio(a: Color32, b: Color32) -> f32 {
    fn lum(c: Color32) -> f32 {
        let f = |v: u8| {
            let s = v as f32 / 255.0;
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
    }
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_meets_wcag_aa() {
        for dark in [false, true] {
            for hc in [false, true] {
                let p = Palette::new(dark, Accent::Blue, hc);
                for bg in [p.background, p.surface, p.elevated] {
                    assert!(
                        contrast_ratio(p.text, bg) >= 7.0,
                        "primary text dark={dark} hc={hc}"
                    );
                    assert!(
                        contrast_ratio(p.text_secondary, bg) >= 4.5,
                        "secondary text dark={dark} hc={hc}"
                    );
                }
            }
        }
        let hud_bg = Color32::from_rgb(18, 18, 20);
        assert!(contrast_ratio(hud::TEXT, hud_bg) >= 7.0);
        assert!(contrast_ratio(hud::TEXT_DIM, hud_bg) >= 4.5);
    }

    #[test]
    fn text_on_accent_is_legible() {
        // WCAG AA for large/bold UI text (3:1): accent-filled buttons use bold labels.
        for a in Accent::ALL {
            for dark in [false, true] {
                let p = Palette::new(dark, a, false);
                let r = contrast_ratio(p.on_accent, p.accent);
                assert!(r >= 3.0, "{a:?} dark={dark}: {r:.2}");
            }
        }
    }
}
