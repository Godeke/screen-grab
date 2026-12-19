pub mod countdown;
pub mod overlay;
pub mod regions;
pub mod screen;
pub mod scroll;

use crate::capture::countdown::run_delay_countdown;
use crate::capture::overlay::{OverlayResult, run_capture_overlay};
use crate::capture::regions::detect_all_regions;
use crate::capture::screen::FrozenDesktop;
use crate::capture::scroll::{ScrollCaptureConfig, capture_scrolling_region};
use crate::model::{AppSettings, CaptureMode};
use image::RgbaImage;

#[derive(Debug)]
pub struct CaptureResult {
    pub image: RgbaImage,
    pub mode: CaptureMode,
    pub source_title: String,
}

#[derive(Debug)]
pub enum CaptureOutcome {
    Captured(CaptureResult),
    Cancelled,
    Error(String),
}

/// Executes a full end-to-end capture flow:
/// 1. Optional non-activating delay countdown (so menus/popups stay open)
/// 2. Instant virtual-desktop freeze (BitBlt) + Z-ordered window/UI Automation region snapshot
/// 3. Native fullscreen frozen overlay for region/window/screen/drawn-box/scroll selection
/// 4. Either immediate crop from the frozen desktop OR automated scrolling capture + stitching
pub fn run_capture_session(
    mode: CaptureMode,
    delay_seconds: u32,
    settings: &AppSettings,
) -> CaptureOutcome {
    // 1. Optional delay countdown
    if delay_seconds > 0 {
        let completed = run_delay_countdown(delay_seconds);
        if !completed {
            return CaptureOutcome::Cancelled;
        }
    }

    // 2. Freeze desktop pixels immediately
    let desktop = match FrozenDesktop::capture() {
        Ok(d) => d,
        Err(e) => return CaptureOutcome::Error(e),
    };

    // Snapshot visible windows, child panes, UI Automation regions, and scrollable targets
    let pid = std::process::id();
    let regions = detect_all_regions(desktop.rect, pid);

    // 3. Present native Win32 frozen fullscreen overlay
    let overlay_res = match run_capture_overlay(&desktop, regions, mode, settings.show_magnifier) {
        Ok(r) => r,
        Err(e) => return CaptureOutcome::Error(e),
    };

    match overlay_res {
        OverlayResult::Cancelled => CaptureOutcome::Cancelled,

        OverlayResult::StaticCapture { rect, mode, label } => {
            let img = desktop.crop_to_rgba(rect);
            CaptureOutcome::Captured(CaptureResult {
                image: img,
                mode,
                source_title: label,
            })
        }

        OverlayResult::ScrollCapture { rect, label } => {
            let cfg = ScrollCaptureConfig {
                step_delay_ms: settings.scroll_step_delay_ms,
                wheel_clicks: settings.scroll_wheel_clicks,
                max_frames: settings.scroll_max_frames,
            };
            match capture_scrolling_region(rect, &cfg) {
                Ok(img) => CaptureOutcome::Captured(CaptureResult {
                    image: img,
                    mode: CaptureMode::Scrolling,
                    source_title: label,
                }),
                Err(e) => CaptureOutcome::Error(e),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::screen::{enable_per_monitor_dpi_awareness, enumerate_monitors};
    use std::time::Instant;

    #[test]
    fn test_live_desktop_freeze_and_region_detection() {
        enable_per_monitor_dpi_awareness();
        let monitors = enumerate_monitors();
        assert!(!monitors.is_empty(), "Expected at least one monitor");

        let t0 = Instant::now();
        let desktop = FrozenDesktop::capture().expect("Desktop freeze capture failed");
        let freeze_ms = t0.elapsed().as_millis();
        assert!(desktop.width > 0 && desktop.height > 0);

        let t1 = Instant::now();
        let regions = detect_all_regions(desktop.rect, std::process::id());
        let regions_ms = t1.elapsed().as_millis();
        assert!(!regions.is_empty(), "Expected detected regions/monitors");

        println!(
            "Desktop freeze ({}x{}): {}ms | Detected {} regions in {}ms",
            desktop.width,
            desktop.height,
            freeze_ms,
            regions.len(),
            regions_ms
        );
    }
}
