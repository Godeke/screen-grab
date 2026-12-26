#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod capture;
mod editor;
mod library;
mod model;
mod platform;
mod ui;

use capture::screen::enable_per_monitor_dpi_awareness;
use platform::build_app_icon_rgba;
use std::sync::Arc;
use ui::ScreenGrabApp;

fn main() -> eframe::Result<()> {
    enable_per_monitor_dpi_awareness();

    let icon_rgba = build_app_icon_rgba(64);
    let icon_data = egui::IconData {
        rgba: icon_rgba,
        width: 64,
        height: 64,
    };

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("ScreenGrab")
            .with_icon(Arc::new(icon_data))
            .with_inner_size([1200.0, 800.0])
            .with_min_inner_size([780.0, 540.0]),
        ..Default::default()
    };

    eframe::run_native(
        "ScreenGrab",
        native_options,
        Box::new(|cc| Ok(Box::new(ScreenGrabApp::new(cc)))),
    )
}
