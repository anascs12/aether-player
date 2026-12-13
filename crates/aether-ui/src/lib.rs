//! Aether Player's desktop interface (egui on wgpu).
//!
//! [`run`] opens the main window. The interface is organised as:
//! - `app`: state, engine events, actions, persistence and background jobs;
//! - `view`: the video surface and the floating controls drawn over it;
//! - `chrome`: sidebar (playlist, library, recent), welcome screen, toasts;
//! - `menus`, `windows`: the menu bar and secondary windows/dialogs;
//! - `theme`, `icons`, `keys`: design tokens, vector icons, key mapping.

pub mod app;
#[cfg(feature = "dev-automation")]
mod automation;
mod chrome;
mod icons;
mod keys;
mod menus;
mod platform;
pub mod theme;
mod view;
mod windows;

pub use app::{LaunchOptions, Paths};

use aether_core::{APP_ID, APP_NAME};
use app::App;
use eframe::egui::{self, Frame, Margin};
use std::time::Instant;

struct Shell {
    app: Result<App, String>,
    last_viewport_fullscreen: Option<bool>,
    #[cfg(feature = "dev-automation")]
    script: Option<automation::Script>,
}

impl eframe::App for Shell {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let app = match &mut self.app {
            Ok(a) => a,
            Err(e) => {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.add_space(40.0);
                    ui.vertical_centered(|ui| {
                        ui.heading(format!("{APP_NAME} could not start"));
                        ui.label(e.as_str());
                    });
                });
                return;
            }
        };
        let now = Instant::now();
        app.update();
        app.handle_input();
        #[cfg(feature = "dev-automation")]
        if let Some(s) = &mut self.script {
            s.tick(app, &ctx);
        }

        // Follow full-screen changes made by the window manager.
        let vp_fs = ctx.input(|i| i.viewport().fullscreen);
        if let Some(fs) = vp_fs {
            if self.last_viewport_fullscreen.is_some_and(|prev| prev != fs) {
                app.ui.fullscreen = fs;
            }
            self.last_viewport_fullscreen = Some(fs);
        }

        let pal = theme::palette(&ctx, &app.settings.appearance);
        let upd = app.presenter.update(now);
        let chrome_visible = !app.ui.fullscreen;
        let mut bounds = ctx.content_rect();
        if chrome_visible {
            let menu = egui::Panel::top("menu-bar")
                .frame(
                    Frame::new()
                        .fill(pal.background)
                        .inner_margin(Margin::symmetric(8, 3)),
                )
                .show(ui, |ui| menus::menu_bar(app, ui));
            bounds.min.y = menu.response.rect.bottom();
            if app.ui.show_sidebar {
                egui::Panel::right("sidebar")
                    .resizable(true)
                    .default_size(310.0)
                    .min_size(230.0)
                    .max_size(560.0)
                    .frame(
                        Frame::new()
                            .fill(pal.surface)
                            .inner_margin(Margin::symmetric(10, 4)),
                    )
                    .show(ui, |ui| chrome::sidebar(app, ui, &pal));
            }
        }
        egui::CentralPanel::no_frame().show(ui, |ui| {
            if app.has_media() {
                view::player(app, ui, &upd);
            } else {
                chrome::welcome(app, ui, &pal);
            }
        });
        windows::all(app, &ctx, &pal, bounds);
        chrome::toasts(app, &ctx, &pal);
        view::drop_overlay(&ctx, pal.accent);

        if let Some(d) = upd.next_wake {
            ctx.request_repaint_after(d);
        }
        if let Some(t) = app.next_deadline() {
            ctx.request_repaint_after(t.saturating_duration_since(Instant::now()));
        }
    }

    fn on_exit(&mut self) {
        if let Ok(app) = &mut self.app {
            app.shutdown();
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 1.0]
    }
}

/// The window icon, drawn procedurally: a rounded square with a play glyph.
fn app_icon() -> egui::IconData {
    const N: usize = 128;
    let mut rgba = vec![0u8; N * N * 4];
    let r = 28.0f32;
    let half = N as f32 / 2.0;
    for y in 0..N {
        for x in 0..N {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            // Signed distance to a rounded square (1 px anti-aliasing).
            let dx = (fx - half).abs() - (half - 6.0 - r);
            let dy = (fy - half).abs() - (half - 6.0 - r);
            let d = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt() + dx.max(dy).min(0.0) - r;
            let a = (0.5 - d).clamp(0.0, 1.0);
            if a == 0.0 {
                continue;
            }
            let t = fy / N as f32;
            let (mut cr, mut cg, mut cb) = (10.0 + 90.0 * t, 132.0 - 60.0 * t, 255.0 - 20.0 * t);
            // Play triangle with corners (46,36), (46,92), (94,64).
            let k = (fx - 46.0) * 28.0 / 48.0;
            if fx >= 46.0 && fy - 36.0 >= k && 92.0 - fy >= k {
                (cr, cg, cb) = (255.0, 255.0, 255.0);
            }
            let i = (y * N + x) * 4;
            rgba[i] = cr as u8;
            rgba[i + 1] = cg as u8;
            rgba[i + 2] = cb as u8;
            rgba[i + 3] = (a * 255.0) as u8;
        }
    }
    egui::IconData {
        rgba,
        width: N as u32,
        height: N as u32,
    }
}

/// Opens the main window and runs until it is closed.
pub fn run(opts: LaunchOptions) -> Result<(), String> {
    let remember = opts.settings.general.remember_window_size;
    let size = opts
        .settings
        .window
        .size
        .filter(|_| remember)
        .unwrap_or([1120.0, 700.0]);
    let maximized = remember && opts.settings.window.maximized;
    let native = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(APP_NAME)
            .with_app_id(APP_ID)
            .with_inner_size(size)
            .with_maximized(maximized)
            .with_min_inner_size(aether_core::settings::WindowState::MIN)
            .with_drag_and_drop(true)
            .with_icon(app_icon()),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native(
        APP_NAME,
        native,
        Box::new(move |cc| {
            let Some(rs) = &cc.wgpu_render_state else {
                return Err("the GPU renderer is unavailable".into());
            };
            aether_renderer::install(rs);
            let app = App::new(cc.egui_ctx.clone(), opts);
            Ok(Box::new(Shell {
                app,
                last_viewport_fullscreen: None,
                #[cfg(feature = "dev-automation")]
                script: automation::Script::from_env(),
            }))
        }),
    )
    .map_err(|e| e.to_string())
}
