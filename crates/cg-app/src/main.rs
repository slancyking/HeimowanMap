#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod controller;
mod game_text;
mod local_maps;
mod map_package;
mod map_source;
mod update;

use controller::AppController;
use eframe::egui::{self, pos2, ViewportBuilder, ViewportCommand, WindowLevel};
use eframe::App;
use std::time::Duration;

const APP_ICON_PNG: &[u8] = include_bytes!("../../../assets/app-icon.png");

struct DesktopApp {
    controller: AppController,
    presentation: cg_ui::app::MapperUi,
    applied_window_level: Option<bool>,
    applied_title: Option<String>,
}

impl DesktopApp {
    fn new(controller: AppController) -> Self {
        Self {
            controller,
            presentation: cg_ui::app::MapperUi::default(),
            applied_window_level: None,
            applied_title: None,
        }
    }
}

impl App for DesktopApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.controller.poll_if_due();
        if self.controller.exit_requested() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(
            if self.controller.needs_fast_repaint() {
                100
            } else {
                1000
            },
        ));
        let top_most = self.controller.top_most();
        if self.applied_window_level != Some(top_most) {
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(if top_most {
                WindowLevel::AlwaysOnTop
            } else {
                WindowLevel::Normal
            }));
            self.applied_window_level = Some(top_most);
        }
        let title = self.controller.window_title();
        if self.applied_title.as_deref() != Some(title.as_str()) {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.applied_title = Some(title);
        }
        let viewport = ctx.input(|input| input.viewport().clone());
        if viewport.minimized != Some(true) && viewport.maximized != Some(true) {
            if let (Some(outer), Some(inner)) = (viewport.outer_rect, viewport.inner_rect) {
                let width = inner.width().round();
                let height = inner.height().round();
                if width >= 320.0 && height >= 240.0 {
                    self.controller
                        .set_window_bounds(cg_settings::WindowBounds {
                            x: outer.min.x.round() as i32,
                            y: outer.min.y.round() as i32,
                            width: width as u32,
                            height: height as u32,
                        });
                }
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let view = self.controller.view_model();
        let actions = self.presentation.show(ui, &view);
        for action in actions {
            self.controller.apply(action);
        }
        self.controller.poll_if_due();
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.controller.flush_settings();
    }
}

fn main() -> eframe::Result {
    update::cleanup_update_backup();
    let controller = AppController::new();
    let saved_bounds = controller.window_bounds();
    let initial_title = controller.window_title();
    let mut viewport = ViewportBuilder::default()
        .with_title(initial_title.clone())
        .with_min_inner_size([920.0, 620.0]);
    let icon = eframe::icon_data::from_png_bytes(APP_ICON_PNG)
        .expect("the embedded application icon must be a valid PNG");
    viewport = viewport.with_icon(icon);
    if let Some(bounds) = saved_bounds {
        viewport = viewport
            .with_inner_size([bounds.width as f32, bounds.height as f32])
            .with_position(pos2(bounds.x as f32, bounds.y as f32));
    } else {
        viewport = viewport.with_inner_size([1180.0, 760.0]);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        &initial_title,
        options,
        Box::new(|creation| {
            cg_ui::app::MapperUi::install_fonts(&creation.egui_ctx);
            Ok(Box::new(DesktopApp::new(controller)))
        }),
    )
}
