use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Integer pixel rectangle in virtual screen coordinates (may have negative x/y on multi-monitor setups).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RectI {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl RectI {
    pub fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width: width.max(0),
            height: height.max(0),
        }
    }

    pub fn from_ltrb(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        let x = left.min(right);
        let y = top.min(bottom);
        let w = (right - left).abs();
        let h = (bottom - top).abs();
        Self {
            x,
            y,
            width: w,
            height: h,
        }
    }

    pub fn right(&self) -> i32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.height
    }

    pub fn is_empty(&self) -> bool {
        self.width <= 0 || self.height <= 0
    }

    pub fn area(&self) -> i64 {
        (self.width as i64).max(0) * (self.height as i64).max(0)
    }

    pub fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.right() && py >= self.y && py < self.bottom()
    }

    pub fn intersect(&self, other: &RectI) -> RectI {
        let l = self.x.max(other.x);
        let t = self.y.max(other.y);
        let r = self.right().min(other.right());
        let b = self.bottom().min(other.bottom());
        if r <= l || b <= t {
            RectI::default()
        } else {
            RectI::new(l, t, r - l, b - t)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptureMode {
    /// Smart mode: auto-detects UI regions, windows, monitors, scrollable regions, OR click-and-drag custom rect.
    AllInOne,
    /// Full monitor or entire virtual desktop capture.
    FullScreen,
    /// Entire top-level window capture.
    Window,
    /// Automatic UI region or drawn rectangle capture.
    Region,
    /// Scrolling region capture with automatic stitching.
    Scrolling,
}

impl CaptureMode {
    pub fn label(self) -> &'static str {
        match self {
            CaptureMode::AllInOne => "All-in-One",
            CaptureMode::FullScreen => "Full Screen",
            CaptureMode::Window => "Window",
            CaptureMode::Region => "Region",
            CaptureMode::Scrolling => "Scrolling",
        }
    }

    pub fn all() -> [CaptureMode; 5] {
        [
            CaptureMode::AllInOne,
            CaptureMode::FullScreen,
            CaptureMode::Window,
            CaptureMode::Region,
            CaptureMode::Scrolling,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionKind {
    Monitor,
    Window,
    ClientArea,
    UiRegion,
    ScrollableRegion,
}

impl RegionKind {
    pub fn label(self) -> &'static str {
        match self {
            RegionKind::Monitor => "Screen",
            RegionKind::Window => "Window",
            RegionKind::ClientArea => "Window Body",
            RegionKind::UiRegion => "UI Region",
            RegionKind::ScrollableRegion => "Scrollable Region",
        }
    }
}

#[derive(Debug, Clone)]
pub struct DetectedRegion {
    pub rect: RectI,
    pub kind: RegionKind,
    pub label: String,
    pub scrollable_v: bool,
    pub scrollable_h: bool,
    #[allow(dead_code)]
    pub hwnd: isize,
    pub z_order: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RgbaColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl RgbaColor {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const RED: Self = Self::new(239, 68, 68, 255);
    pub const ORANGE: Self = Self::new(249, 115, 22, 255);
    pub const YELLOW: Self = Self::new(250, 204, 21, 255);
    pub const GREEN: Self = Self::new(34, 197, 94, 255);
    pub const CYAN: Self = Self::new(6, 182, 212, 255);
    pub const BLUE: Self = Self::new(59, 130, 246, 255);
    pub const PURPLE: Self = Self::new(168, 85, 247, 255);
    pub const WHITE: Self = Self::new(255, 255, 255, 255);
    pub const BLACK: Self = Self::new(17, 24, 39, 255);

    pub fn to_egui(self) -> egui::Color32 {
        egui::Color32::from_rgba_unmultiplied(self.r, self.g, self.b, self.a)
    }

    pub fn from_egui(c: egui::Color32) -> Self {
        Self::new(c.r(), c.g(), c.b(), c.a())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum AnnotationKind {
    Arrow {
        start: [f32; 2],
        end: [f32; 2],
    },
    Rect {
        min: [f32; 2],
        max: [f32; 2],
        filled: bool,
        rounding: f32,
    },
    Ellipse {
        min: [f32; 2],
        max: [f32; 2],
        filled: bool,
    },
    Line {
        start: [f32; 2],
        end: [f32; 2],
    },
    Highlight {
        min: [f32; 2],
        max: [f32; 2],
    },
    Freehand {
        points: Vec<[f32; 2]>,
    },
    Text {
        pos: [f32; 2],
        text: String,
        font_size: f32,
        bg_fill: bool,
    },
    StepBadge {
        center: [f32; 2],
        number: u32,
        radius: f32,
    },
    Blur {
        min: [f32; 2],
        max: [f32; 2],
        block_size: u32,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Annotation {
    pub id: u64,
    pub color: RgbaColor,
    pub stroke_width: f32,
    pub kind: AnnotationKind,
}

impl Annotation {
    pub fn bounding_box(&self) -> ([f32; 2], [f32; 2]) {
        match &self.kind {
            AnnotationKind::Arrow { start, end } | AnnotationKind::Line { start, end } => (
                [start[0].min(end[0]), start[1].min(end[1])],
                [start[0].max(end[0]), start[1].max(end[1])],
            ),
            AnnotationKind::Rect { min, max, .. }
            | AnnotationKind::Ellipse { min, max, .. }
            | AnnotationKind::Highlight { min, max }
            | AnnotationKind::Blur { min, max, .. } => (
                [min[0].min(max[0]), min[1].min(max[1])],
                [min[0].max(max[0]), min[1].max(max[1])],
            ),
            AnnotationKind::Freehand { points } => {
                if points.is_empty() {
                    ([0.0, 0.0], [0.0, 0.0])
                } else {
                    let mut min = points[0];
                    let mut max = points[0];
                    for p in points {
                        min[0] = min[0].min(p[0]);
                        min[1] = min[1].min(p[1]);
                        max[0] = max[0].max(p[0]);
                        max[1] = max[1].max(p[1]);
                    }
                    (min, max)
                }
            }
            AnnotationKind::Text {
                pos,
                text,
                font_size,
                ..
            } => {
                let lines = text.lines().count().max(1) as f32;
                let max_chars = text.lines().map(|l| l.chars().count()).max().unwrap_or(4).max(4) as f32;
                let w = (max_chars * font_size * 0.58 + 18.0).max(60.0);
                let h = lines * font_size * 1.3 + 12.0;
                (*pos, [pos[0] + w, pos[1] + h])
            }
            AnnotationKind::StepBadge { center, radius, .. } => (
                [center[0] - radius, center[1] - radius],
                [center[0] + radius, center[1] + radius],
            ),
        }
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        match &mut self.kind {
            AnnotationKind::Arrow { start, end } | AnnotationKind::Line { start, end } => {
                start[0] += dx;
                start[1] += dy;
                end[0] += dx;
                end[1] += dy;
            }
            AnnotationKind::Rect { min, max, .. }
            | AnnotationKind::Ellipse { min, max, .. }
            | AnnotationKind::Highlight { min, max }
            | AnnotationKind::Blur { min, max, .. } => {
                min[0] += dx;
                min[1] += dy;
                max[0] += dx;
                max[1] += dy;
            }
            AnnotationKind::Freehand { points } => {
                for p in points {
                    p[0] += dx;
                    p[1] += dy;
                }
            }
            AnnotationKind::Text { pos, .. } => {
                pos[0] += dx;
                pos[1] += dy;
            }
            AnnotationKind::StepBadge { center, .. } => {
                center[0] += dx;
                center[1] += dy;
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptureMetadata {
    pub id: String,
    pub created_at: DateTime<Local>,
    pub mode: CaptureMode,
    pub source_title: String,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub annotations: Vec<Annotation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub fn label(self) -> &'static str {
        match self {
            ThemeMode::System => "System (Windows)",
            ThemeMode::Light => "Light",
            ThemeMode::Dark => "Dark",
        }
    }

    pub fn all() -> [ThemeMode; 3] {
        [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub library_dir: PathBuf,
    pub delay_seconds: u32,
    pub default_mode: CaptureMode,
    pub auto_copy_to_clipboard: bool,
    pub hide_editor_on_capture: bool,
    pub show_magnifier: bool,
    pub scroll_step_delay_ms: u64,
    pub scroll_wheel_clicks: i32,
    pub scroll_max_frames: usize,
    pub use_print_screen_hotkey: bool,
    #[serde(default)]
    pub theme_mode: ThemeMode,
    #[serde(default = "default_true")]
    pub use_system_accent: bool,
}

fn default_true() -> bool {
    true
}

impl Default for AppSettings {
    fn default() -> Self {
        let base_dir = directories::ProjectDirs::from("com", "ScreenGrab", "ScreenGrab")
            .map(|d| d.data_local_dir().to_path_buf())
            .unwrap_or_else(|| PathBuf::from("./ScreenGrabData"));
        Self {
            library_dir: base_dir.join("Library"),
            delay_seconds: 0,
            default_mode: CaptureMode::AllInOne,
            auto_copy_to_clipboard: true,
            hide_editor_on_capture: true,
            show_magnifier: true,
            scroll_step_delay_ms: 170,
            scroll_wheel_clicks: 4,
            scroll_max_frames: 45,
            use_print_screen_hotkey: true,
            theme_mode: ThemeMode::System,
            use_system_accent: true,
        }
    }
}

impl AppSettings {
    pub fn config_path() -> PathBuf {
        let base_dir = directories::ProjectDirs::from("com", "ScreenGrab", "ScreenGrab")
            .map(|d| d.config_dir().to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));
        base_dir.join("settings.json")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(s) = serde_json::from_str::<AppSettings>(&raw) {
                return s;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(raw) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, raw);
        }
    }
}
