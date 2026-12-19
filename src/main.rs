#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod capture;
mod editor;
mod library;
mod model;
mod platform;
mod ui;

use capture::screen::enable_per_monitor_dpi_awareness;
use ui::ScreenGrabApp;

fn main() -> eframe::Result<()> {
    enable_per_monitor_dpi_awareness();

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("ScreenGrab")
            .with_inner_size([1180.0, 780.0])
            .with_min_inner_size([760.0, 520.0]),
        ..Default::default()
    };

    eframe::run_native(
        "ScreenGrab",
        native_options,
        Box::new(|cc| Ok(Box::new(ScreenGrabApp::new(cc)))),
    )
}
