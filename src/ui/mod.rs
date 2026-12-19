pub mod canvas;
pub mod library_view;

use crate::capture::{CaptureOutcome, run_capture_session, screen::copy_rgba_to_clipboard};
use crate::editor::{EditorDocument, EditorTool};
use crate::library::CaptureLibrary;
use crate::model::{AppSettings, CaptureMode, RgbaColor};
use crate::platform::{HotkeyStatus, PlatformEvent, spawn_platform_listener};
use crate::ui::canvas::{CanvasInteractionState, ToolStyle, show_editor_canvas};
use crate::ui::library_view::{
    LibraryAction, ThumbnailCache, show_library_grid, show_recent_tray,
};
use crossbeam_channel::{Receiver, Sender, unbounded};
use egui::{Color32, ColorImage, RichText, TextureHandle, TextureOptions, ViewportCommand};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveTab {
    Editor,
    Library,
    Settings,
}

pub struct ScreenGrabApp {
    settings: AppSettings,
    library: CaptureLibrary,
    doc: Option<EditorDocument>,
    doc_texture: Option<TextureHandle>,
    thumbs: ThumbnailCache,

    active_tab: ActiveTab,
    capture_mode: CaptureMode,
    tool: EditorTool,
    style: ToolStyle,
    canvas_state: CanvasInteractionState,

    // Library filters
    library_search: String,
    library_mode_filter: Option<CaptureMode>,

    // Async capture & platform integration
    platform_rx: Receiver<PlatformEvent>,
    capture_tx: Sender<CaptureOutcome>,
    capture_rx: Receiver<CaptureOutcome>,
    capture_in_progress: bool,
    pending_capture: Option<(CaptureMode, u32, Instant)>,
    hotkey_status: HotkeyStatus,

    // UI feedback
    status_message: String,
    status_time: Instant,
    show_recent_tray: bool,
}

impl ScreenGrabApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        apply_dark_theme(&cc.egui_ctx);

        let settings = AppSettings::load();
        let library = CaptureLibrary::open(settings.library_dir.clone());
        let capture_mode = settings.default_mode;

        let (platform_tx, platform_rx) = unbounded::<PlatformEvent>();
        let (capture_tx, capture_rx) = unbounded::<CaptureOutcome>();

        let ctx_clone = cc.egui_ctx.clone();
        let hotkey_status = spawn_platform_listener(
            settings.use_print_screen_hotkey,
            platform_tx,
            Arc::new(move || ctx_clone.request_repaint()),
        );

        let mut app = Self {
            settings,
            library,
            doc: None,
            doc_texture: None,
            thumbs: ThumbnailCache::default(),
            active_tab: ActiveTab::Editor,
            capture_mode,
            tool: EditorTool::Arrow,
            style: ToolStyle::default(),
            canvas_state: CanvasInteractionState::default(),
            library_search: String::new(),
            library_mode_filter: None,
            platform_rx,
            capture_tx,
            capture_rx,
            capture_in_progress: false,
            pending_capture: None,
            hotkey_status,
            status_message: "Ready • Press Ctrl+Shift+X (or PrintScreen) to capture".to_string(),
            status_time: Instant::now(),
            show_recent_tray: true,
        };

        // Load most recent capture into editor on startup if one exists
        if let Some(first_id) = app.library.entries.first().map(|e| e.meta.id.clone()) {
            app.open_library_item(&first_id);
        }
        app
    }

    fn set_status(&mut self, msg: impl Into<String>) {
        self.status_message = msg.into();
        self.status_time = Instant::now();
    }

    fn start_capture(&mut self, ctx: &egui::Context, mode: CaptureMode, override_delay: Option<u32>) {
        if self.capture_in_progress || self.pending_capture.is_some() {
            return;
        }
        let delay = override_delay.unwrap_or(self.settings.delay_seconds);
        if self.settings.hide_editor_on_capture {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
            // Give DWM ~140ms to finish minimizing the editor before freezing the desktop
            self.pending_capture = Some((mode, delay, Instant::now() + Duration::from_millis(140)));
            ctx.request_repaint_after(Duration::from_millis(150));
        } else {
            self.spawn_capture_worker(ctx, mode, delay);
        }
    }

    fn spawn_capture_worker(&mut self, ctx: &egui::Context, mode: CaptureMode, delay: u32) {
        self.capture_in_progress = true;
        let tx = self.capture_tx.clone();
        let settings = self.settings.clone();
        let ctx_clone = ctx.clone();

        std::thread::Builder::new()
            .name("screen-grab-capture-worker".to_string())
            .spawn(move || {
                let outcome = run_capture_session(mode, delay, &settings);
                let _ = tx.send(outcome);
                ctx_clone.request_repaint();
            })
            .ok();
    }

    fn poll_events(&mut self, ctx: &egui::Context) {
        // Fire deferred capture once minimize animation finishes
        if let Some((mode, delay, fire_at)) = self.pending_capture {
            if Instant::now() >= fire_at {
                self.pending_capture = None;
                self.spawn_capture_worker(ctx, mode, delay);
            } else {
                ctx.request_repaint_after(Duration::from_millis(25));
            }
        }

        // Handle tray & global hotkey events
        while let Ok(ev) = self.platform_rx.try_recv() {
            match ev {
                PlatformEvent::TriggerCapture {
                    mode,
                    override_delay,
                } => {
                    self.start_capture(ctx, mode, override_delay);
                }
                PlatformEvent::ShowEditor => {
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
                PlatformEvent::Quit => {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }

        // Handle completed capture worker results
        while let Ok(outcome) = self.capture_rx.try_recv() {
            self.capture_in_progress = false;
            match outcome {
                CaptureOutcome::Captured(cap) => {
                    let w = cap.image.width();
                    let h = cap.image.height();
                    let mut copied_note = "";
                    if self.settings.auto_copy_to_clipboard {
                        if copy_rgba_to_clipboard(&cap.image).is_ok() {
                            copied_note = " & copied to clipboard";
                        }
                    }

                    match self
                        .library
                        .save_new_capture(&cap.image, cap.mode, cap.source_title.clone())
                    {
                        Ok(entry) => {
                            let id = entry.meta.id.clone();
                            self.doc = Some(EditorDocument::new(
                                id.clone(),
                                entry.meta.source_title,
                                cap.image,
                                Vec::new(),
                            ));
                            self.doc_texture = None;
                            self.canvas_state = CanvasInteractionState::default();
                            self.active_tab = ActiveTab::Editor;
                            self.set_status(format!(
                                "Captured {} ({w}×{h}) • Saved to library{copied_note}",
                                cap.mode.label()
                            ));
                        }
                        Err(e) => {
                            self.set_status(format!("Capture succeeded but save failed: {e}"));
                        }
                    }
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
                CaptureOutcome::Cancelled => {
                    self.set_status("Capture cancelled");
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                }
                CaptureOutcome::Error(err) => {
                    self.set_status(format!("Capture error: {err}"));
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                }
            }
        }
    }

    fn open_library_item(&mut self, id: &str) {
        let Some(entry) = self.library.entries.iter().find(|e| e.meta.id == id).cloned() else {
            return;
        };
        match self.library.load_image(id) {
            Ok(img) => {
                self.doc = Some(EditorDocument::new(
                    entry.meta.id,
                    entry.meta.source_title,
                    img,
                    entry.meta.annotations,
                ));
                self.doc_texture = None;
                self.canvas_state = CanvasInteractionState::default();
                self.active_tab = ActiveTab::Editor;
            }
            Err(e) => self.set_status(format!("Failed to open capture: {e}")),
        }
    }

    fn persist_current_annotations(&mut self) {
        if let Some(ref mut doc) = self.doc {
            if doc.dirty {
                let preview = doc.flattened_image();
                let id = doc.capture_id.clone();
                if self
                    .library
                    .save_annotations(&id, &doc.annotations, Some(&preview))
                    .is_ok()
                {
                    doc.dirty = false;
                    self.thumbs.invalidate(&id);
                }
            }
        }
    }

    fn copy_current_to_clipboard(&mut self) {
        if let Some(ref doc) = self.doc {
            let flat = doc.flattened_image();
            match copy_rgba_to_clipboard(&flat) {
                Ok(()) => self.set_status(format!(
                    "Copied annotated image ({}×{}) to clipboard",
                    flat.width(),
                    flat.height()
                )),
                Err(e) => self.set_status(format!("Clipboard copy failed: {e}")),
            }
        }
    }

    fn export_current_as(&mut self) {
        let Some(ref doc) = self.doc else {
            return;
        };
        let default_name = format!("capture_{}.png", doc.capture_id);
        let dialog = rfd::FileDialog::new()
            .set_file_name(&default_name)
            .add_filter("PNG Image", &["png"])
            .add_filter("JPEG Image", &["jpg", "jpeg"])
            .add_filter("WebP Image", &["webp"])
            .add_filter("BMP Image", &["bmp"]);

        if let Some(path) = dialog.save_file() {
            let flat = doc.flattened_image();
            match flat.save(&path) {
                Ok(()) => self.set_status(format!("Exported to {}", path.display())),
                Err(e) => self.set_status(format!("Export failed: {e}")),
            }
        }
    }

    fn handle_library_action(&mut self, action: LibraryAction) {
        match action {
            LibraryAction::Open(id) => {
                self.persist_current_annotations();
                self.open_library_item(&id);
            }
            LibraryAction::Copy(id) => {
                if let Some(entry) = self.library.entries.iter().find(|e| e.meta.id == id).cloned()
                {
                    if let Ok(base) = self.library.load_image(&id) {
                        let flat = crate::editor::render::render_annotated(
                            &base,
                            &entry.meta.annotations,
                        );
                        if copy_rgba_to_clipboard(&flat).is_ok() {
                            self.set_status("Copied capture to clipboard");
                        }
                    }
                }
            }
            LibraryAction::Reveal(id) => {
                self.library.reveal_in_explorer(&id);
            }
            LibraryAction::Delete(id) => {
                let is_open = self.doc.as_ref().is_some_and(|d| d.capture_id == id);
                let _ = self.library.delete(&id);
                self.thumbs.invalidate(&id);
                if is_open {
                    self.doc = None;
                    self.doc_texture = None;
                    if let Some(next_id) = self.library.entries.first().map(|e| e.meta.id.clone()) {
                        self.open_library_item(&next_id);
                    }
                }
                self.set_status("Deleted capture from library");
            }
        }
    }

    fn handle_editor_shortcuts(&mut self, ctx: &egui::Context) {
        if self.active_tab != ActiveTab::Editor {
            return;
        }
        let typing_text = ctx.wants_keyboard_input();

        ctx.input(|i| {
            if i.modifiers.ctrl && i.key_pressed(egui::Key::C) && !typing_text {
                self.copy_current_to_clipboard();
            }
            if i.modifiers.ctrl && i.key_pressed(egui::Key::S) {
                self.export_current_as();
            }
            if i.modifiers.ctrl && i.key_pressed(egui::Key::Z) && !typing_text {
                if i.modifiers.shift {
                    if let Some(ref mut d) = self.doc {
                        if d.redo() {
                            self.set_status("Redo");
                        }
                    }
                } else if let Some(ref mut d) = self.doc {
                    if d.undo() {
                        self.set_status("Undo");
                    }
                }
            }
            if i.modifiers.ctrl && i.key_pressed(egui::Key::Y) && !typing_text {
                if let Some(ref mut d) = self.doc {
                    if d.redo() {
                        self.set_status("Redo");
                    }
                }
            }
            if i.modifiers.ctrl && i.key_pressed(egui::Key::Num0) {
                self.canvas_state.fit_requested = true;
            }
            if i.modifiers.ctrl && i.key_pressed(egui::Key::Num1) {
                self.canvas_state.zoom = 1.0;
                self.canvas_state.pan = egui::Vec2::ZERO;
            }

            if !typing_text && !i.modifiers.ctrl && !i.modifiers.alt {
                if i.key_pressed(egui::Key::V) {
                    self.tool = EditorTool::Select;
                } else if i.key_pressed(egui::Key::A) {
                    self.tool = EditorTool::Arrow;
                } else if i.key_pressed(egui::Key::R) {
                    self.tool = EditorTool::Rect;
                } else if i.key_pressed(egui::Key::E) {
                    self.tool = EditorTool::Ellipse;
                } else if i.key_pressed(egui::Key::L) {
                    self.tool = EditorTool::Line;
                } else if i.key_pressed(egui::Key::H) {
                    self.tool = EditorTool::Highlight;
                    self.style.color = RgbaColor::YELLOW;
                } else if i.key_pressed(egui::Key::P) {
                    self.tool = EditorTool::Freehand;
                } else if i.key_pressed(egui::Key::T) {
                    self.tool = EditorTool::Text;
                } else if i.key_pressed(egui::Key::N) {
                    self.tool = EditorTool::StepBadge;
                } else if i.key_pressed(egui::Key::B) {
                    self.tool = EditorTool::Blur;
                } else if i.key_pressed(egui::Key::C) {
                    self.tool = EditorTool::Crop;
                } else if i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace) {
                    if let Some(ref mut d) = self.doc {
                        if d.delete_selected() {
                            self.canvas_state.editing_text_id = None;
                        }
                    }
                }
            }
        });

        self.persist_current_annotations();
    }
}

impl eframe::App for ScreenGrabApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_events(ctx);
        self.handle_editor_shortcuts(ctx);

        // Ensure GPU texture matches current EditorDocument
        if let Some(ref mut doc) = self.doc {
            if doc.texture_dirty || self.doc_texture.is_none() {
                let size = [doc.base_image.width() as usize, doc.base_image.height() as usize];
                let color_img = ColorImage::from_rgba_unmultiplied(size, doc.base_image.as_raw());
                self.doc_texture = Some(ctx.load_texture(
                    format!("editor_doc_{}", doc.capture_id),
                    color_img,
                    TextureOptions::LINEAR,
                ));
                doc.texture_dirty = false;
            }
        }

        // 1. TOP HEADER BAR (Capture controls + Tabs + Export actions)
        egui::TopBottomPanel::top("top_header_bar")
            .exact_height(48.0)
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;

                    // Signature Snagit-inspired Red/Amber Capture Button
                    let cap_btn = egui::Button::new(
                        RichText::new("●  Capture")
                            .strong()
                            .size(14.0)
                            .color(Color32::WHITE),
                    )
                    .fill(Color32::from_rgb(220, 38, 38))
                    .corner_radius(6.0)
                    .min_size(egui::vec2(98.0, 32.0));

                    if ui
                        .add_enabled(!self.capture_in_progress, cap_btn)
                        .on_hover_text("Start capture (Global hotkey: Ctrl+Shift+X or PrintScreen)")
                        .clicked()
                    {
                        self.start_capture(ctx, self.capture_mode, None);
                    }

                    // Capture Mode selector
                    egui::ComboBox::from_id_salt("capture_mode_combo")
                        .selected_text(self.capture_mode.label())
                        .width(105.0)
                        .show_ui(ui, |ui| {
                            for m in CaptureMode::all() {
                                if ui.selectable_value(&mut self.capture_mode, m, m.label()).changed()
                                {
                                    self.settings.default_mode = m;
                                    self.settings.save();
                                }
                            }
                        });

                    // Capture Delay selector (Requirement 5)
                    let delay_label = if self.settings.delay_seconds == 0 {
                        "No Delay".to_string()
                    } else {
                        format!("{}s Delay", self.settings.delay_seconds)
                    };
                    egui::ComboBox::from_id_salt("capture_delay_combo")
                        .selected_text(delay_label)
                        .width(86.0)
                        .show_ui(ui, |ui| {
                            for sec in [0u32, 2, 3, 5, 10] {
                                let lbl = if sec == 0 {
                                    "No Delay".to_string()
                                } else {
                                    format!("{sec}s Delay")
                                };
                                if ui
                                    .selectable_value(&mut self.settings.delay_seconds, sec, lbl)
                                    .changed()
                                {
                                    self.settings.save();
                                }
                            }
                        });

                    ui.separator();

                    // View Tabs
                    ui.selectable_value(&mut self.active_tab, ActiveTab::Editor, "Editor");
                    ui.selectable_value(
                        &mut self.active_tab,
                        ActiveTab::Library,
                        format!("Library ({})", self.library.entries.len()),
                    );
                    ui.selectable_value(&mut self.active_tab, ActiveTab::Settings, "Settings");

                    // Right-side Quick Export Actions
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let has_doc = self.doc.is_some();

                        if ui
                            .add_enabled(
                                has_doc,
                                egui::Button::new(
                                    RichText::new("Copy (Ctrl+C)").strong().color(Color32::BLACK),
                                )
                                .fill(Color32::from_rgb(255, 190, 11)),
                            )
                            .clicked()
                        {
                            self.copy_current_to_clipboard();
                        }

                        if ui
                            .add_enabled(has_doc, egui::Button::new("Save As…"))
                            .clicked()
                        {
                            self.export_current_as();
                        }

                        if let Some(ref mut doc) = self.doc {
                            let can_redo = !doc.redo_stack.is_empty();
                            let can_undo = !doc.undo_stack.is_empty();
                            if ui
                                .add_enabled(can_redo, egui::Button::new("Redo"))
                                .on_hover_text("Ctrl+Y")
                                .clicked()
                            {
                                doc.redo();
                            }
                            if ui
                                .add_enabled(can_undo, egui::Button::new("Undo"))
                                .on_hover_text("Ctrl+Z")
                                .clicked()
                            {
                                doc.undo();
                            }
                        }
                    });
                });
            });

        // 2. BOTTOM STATUS BAR
        egui::TopBottomPanel::bottom("status_bar")
            .exact_height(24.0)
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(
                        RichText::new(&self.status_message)
                            .size(11.5)
                            .color(Color32::from_rgb(175, 184, 198)),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.active_tab == ActiveTab::Editor {
                            let lbl = if self.show_recent_tray {
                                "Hide Tray ▼"
                            } else {
                                "Recent Tray ▲"
                            };
                            if ui.small_button(lbl).clicked() {
                                self.show_recent_tray = !self.show_recent_tray;
                            }
                        }
                        if let Some(ref doc) = self.doc {
                            ui.label(
                                RichText::new(format!(
                                    "{}×{} px  •  {}%  •  {}",
                                    doc.base_image.width(),
                                    doc.base_image.height(),
                                    (self.canvas_state.zoom * 100.0).round() as i32,
                                    doc.source_title
                                ))
                                .size(11.5)
                                .color(Color32::from_rgb(140, 148, 162)),
                            );
                        }
                    });
                });
            });

        // 3. BOTTOM RECENT CAPTURES FILMSTRIP (in Editor mode)
        if self.active_tab == ActiveTab::Editor && self.show_recent_tray {
            let active_id = self.doc.as_ref().map(|d| d.capture_id.clone());
            let mut tray_action = None;
            egui::TopBottomPanel::bottom("recent_tray_panel")
                .exact_height(132.0)
                .show(ctx, |ui| {
                    tray_action = show_recent_tray(
                        ui,
                        &self.library,
                        &mut self.thumbs,
                        active_id.as_deref(),
                    );
                });
            if let Some(act) = tray_action {
                self.handle_library_action(act);
            }
        }

        // 4. MAIN WORKSPACE CONTENT
        match self.active_tab {
            ActiveTab::Editor => self.show_editor_view(ctx),
            ActiveTab::Library => {
                let active_id = self.doc.as_ref().map(|d| d.capture_id.clone());
                let mut lib_action = None;
                egui::CentralPanel::default().show(ctx, |ui| {
                    lib_action = show_library_grid(
                        ui,
                        &self.library,
                        &mut self.thumbs,
                        &mut self.library_search,
                        &mut self.library_mode_filter,
                        active_id.as_deref(),
                    );
                });
                if let Some(act) = lib_action {
                    self.handle_library_action(act);
                }
            }
            ActiveTab::Settings => self.show_settings_view(ctx),
        }
    }
}

impl ScreenGrabApp {
    fn show_editor_view(&mut self, ctx: &egui::Context) {
        // Left Vertical Tool Palette
        egui::SidePanel::left("editor_tool_palette")
            .exact_width(92.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.add_space(6.0);
                ui.label(
                    RichText::new("TOOLS")
                        .size(10.5)
                        .strong()
                        .color(Color32::from_rgb(130, 138, 152)),
                );
                ui.add_space(4.0);
                for t in EditorTool::all() {
                    let selected = self.tool == t;
                    let btn = egui::Button::new(
                        RichText::new(t.short_name())
                            .size(12.5)
                            .color(if selected {
                                Color32::BLACK
                            } else {
                                Color32::from_rgb(225, 229, 238)
                            }),
                    )
                    .fill(if selected {
                        Color32::from_rgb(255, 190, 11)
                    } else {
                        Color32::from_rgb(32, 36, 44)
                    })
                    .min_size(egui::vec2(76.0, 28.0));

                    if ui.add(btn).on_hover_text(t.label()).clicked() {
                        self.tool = t;
                        if t == EditorTool::Highlight {
                            self.style.color = RgbaColor::YELLOW;
                        }
                        if t != EditorTool::Crop {
                            self.canvas_state.crop_rect = None;
                        }
                    }
                }
            });

        // Tool Properties Sub-Bar
        egui::TopBottomPanel::top("editor_props_bar")
            .exact_height(38.0)
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(RichText::new("Color:").size(12.0));
                    let presets = [
                        RgbaColor::RED,
                        RgbaColor::ORANGE,
                        RgbaColor::YELLOW,
                        RgbaColor::GREEN,
                        RgbaColor::CYAN,
                        RgbaColor::BLUE,
                        RgbaColor::PURPLE,
                        RgbaColor::WHITE,
                        RgbaColor::BLACK,
                    ];
                    for preset in presets {
                        let is_curr = self.style.color == preset;
                        let (rect, resp) =
                            ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::click());
                        ui.painter()
                            .rect_filled(rect, 4.0, preset.to_egui());
                        if is_curr {
                            ui.painter().rect_stroke(
                                rect.expand(1.5),
                                4.0,
                                egui::Stroke::new(2.0_f32, Color32::WHITE),
                                egui::StrokeKind::Outside,
                            );
                        }
                        if resp.clicked() {
                            self.style.color = preset;
                            if let Some(ref mut doc) = self.doc {
                                if let Some(sel) = doc.selected_mut() {
                                    sel.color = preset;
                                    doc.dirty = true;
                                }
                            }
                        }
                    }

                    // Custom RGB color picker
                    let mut custom_c = self.style.color.to_egui();
                    if ui.color_edit_button_srgba(&mut custom_c).changed() {
                        let picked = RgbaColor::from_egui(custom_c);
                        self.style.color = picked;
                        if let Some(ref mut doc) = self.doc {
                            if let Some(sel) = doc.selected_mut() {
                                sel.color = picked;
                                doc.dirty = true;
                            }
                        }
                    }

                    ui.separator();
                    ui.label(RichText::new("Size:").size(12.0));
                    if ui
                        .add(
                            egui::Slider::new(&mut self.style.stroke_width, 1.0..=16.0)
                                .show_value(true)
                                .fixed_decimals(0),
                        )
                        .changed()
                    {
                        if let Some(ref mut doc) = self.doc {
                            if let Some(sel) = doc.selected_mut() {
                                sel.stroke_width = self.style.stroke_width;
                                doc.dirty = true;
                            }
                        }
                    }

                    if matches!(self.tool, EditorTool::Rect | EditorTool::Ellipse) {
                        ui.separator();
                        ui.checkbox(&mut self.style.filled, "Fill");
                    }

                    if self.tool == EditorTool::Text {
                        ui.separator();
                        ui.label("Font:");
                        ui.add(
                            egui::DragValue::new(&mut self.style.font_size)
                                .range(10.0..=72.0)
                                .speed(1.0),
                        );
                        ui.checkbox(&mut self.style.text_bg_fill, "Backdrop");
                    }

                    if self.tool == EditorTool::Blur {
                        ui.separator();
                        ui.label("Block:");
                        ui.add(
                            egui::DragValue::new(&mut self.style.blur_block_size)
                                .range(4..=32)
                                .speed(1.0),
                        );
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Fit").on_hover_text("Ctrl+0").clicked() {
                            self.canvas_state.fit_requested = true;
                        }
                        if ui.small_button("100%").on_hover_text("Ctrl+1").clicked() {
                            self.canvas_state.zoom = 1.0;
                            self.canvas_state.pan = egui::Vec2::ZERO;
                        }
                        if ui.small_button("+").clicked() {
                            self.canvas_state.zoom = (self.canvas_state.zoom * 1.25).min(8.0);
                        }
                        if ui.small_button("-").clicked() {
                            self.canvas_state.zoom = (self.canvas_state.zoom / 1.25).max(0.05);
                        }
                        if self.doc.as_ref().and_then(|d| d.selected_id).is_some() {
                            ui.separator();
                            if ui
                                .small_button(
                                    RichText::new("Delete Item")
                                        .color(Color32::from_rgb(239, 68, 68)),
                                )
                                .clicked()
                            {
                                if let Some(ref mut d) = self.doc {
                                    d.delete_selected();
                                }
                            }
                        }
                    });
                });
            });

        // Main Interactive Canvas
        let mut annotations_changed = false;
        let mut crop_applied = false;
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(Color32::from_rgb(20, 22, 26)))
            .show(ctx, |ui| {
                if let (Some(doc), Some(tex)) = (self.doc.as_mut(), self.doc_texture.as_ref()) {
                    let res = show_editor_canvas(
                        ui,
                        doc,
                        tex,
                        self.tool,
                        &self.style,
                        &mut self.canvas_state,
                    );
                    annotations_changed = res.annotations_changed;
                    crop_applied = res.crop_applied;
                } else {
                    ui.centered_and_justified(|ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space(60.0);
                            ui.heading(
                                RichText::new("ScreenGrab")
                                    .size(28.0)
                                    .color(Color32::from_rgb(255, 190, 11)),
                            );
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(
                                    "Fast, native Rust screen capture, scrolling stitcher & editor",
                                )
                                .size(14.0)
                                .color(Color32::from_rgb(180, 188, 200)),
                            );
                            ui.add_space(20.0);
                            ui.label("Global Hotkeys:");
                            ui.label("• Ctrl+Shift+X  (or PrintScreen)  —  All-in-One Frozen Capture");
                            ui.label("• Ctrl+Shift+L  —  Scrolling Region Capture & Auto-Stitch");
                            ui.add_space(16.0);
                            if ui
                                .button(RichText::new("Start Capture Now").size(15.0).strong())
                                .clicked()
                            {
                                self.start_capture(ctx, self.capture_mode, None);
                            }
                        });
                    });
                }
            });

        if crop_applied {
            let mut status_msg = None;
            if let Some(ref mut doc) = self.doc {
                let id = doc.capture_id.clone();
                let preview = doc.flattened_image();
                let _ = self.library.replace_base_image(
                    &id,
                    &doc.base_image,
                    &doc.annotations,
                    Some(&preview),
                );
                doc.dirty = false;
                self.thumbs.invalidate(&id);
                status_msg = Some(format!(
                    "Cropped to {}×{} • Saved to library",
                    doc.base_image.width(),
                    doc.base_image.height()
                ));
            }
            if let Some(msg) = status_msg {
                self.set_status(msg);
            }
        } else if annotations_changed {
            self.persist_current_annotations();
        }
    }

    fn show_settings_view(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.heading("Settings");
                ui.separator();

                let mut changed = false;

                ui.group(|ui| {
                    ui.label(RichText::new("Capture Behavior").strong());
                    changed |= ui
                        .checkbox(
                            &mut self.settings.auto_copy_to_clipboard,
                            "Automatically copy every new capture to clipboard",
                        )
                        .changed();
                    changed |= ui
                        .checkbox(
                            &mut self.settings.hide_editor_on_capture,
                            "Minimize editor window when starting a capture",
                        )
                        .changed();
                    changed |= ui
                        .checkbox(
                            &mut self.settings.show_magnifier,
                            "Show 4× pixel magnifier loupe in capture overlay",
                        )
                        .changed();
                });

                ui.add_space(10.0);

                ui.group(|ui| {
                    ui.label(RichText::new("Scrolling Capture Tuning").strong());
                    ui.horizontal(|ui| {
                        ui.label("Scroll settle delay (ms):");
                        changed |= ui
                            .add(
                                egui::Slider::new(&mut self.settings.scroll_step_delay_ms, 80..=500),
                            )
                            .changed();
                    });
                    ui.horizontal(|ui| {
                        ui.label("Wheel clicks per step:");
                        changed |= ui
                            .add(egui::Slider::new(&mut self.settings.scroll_wheel_clicks, 1..=10))
                            .changed();
                    });
                    ui.horizontal(|ui| {
                        ui.label("Max frames per scroll capture:");
                        changed |= ui
                            .add(egui::Slider::new(&mut self.settings.scroll_max_frames, 5..=100))
                            .changed();
                    });
                    ui.label(
                        RichText::new("Tip: Press Esc at any time during a scrolling capture to stop early and stitch what was captured so far.")
                            .size(11.5)
                            .color(Color32::from_rgb(156, 163, 175)),
                    );
                });

                ui.add_space(10.0);

                ui.group(|ui| {
                    ui.label(RichText::new("Global Hotkeys").strong());
                    ui.label(format!(
                        "• Ctrl+Shift+X (All-in-One Capture): {}",
                        if self.hotkey_status.ctrl_shift_x_active {
                            "Active"
                        } else {
                            "Unavailable (claimed by another app)"
                        }
                    ));
                    ui.label(format!(
                        "• Ctrl+Shift+L (Scrolling Capture): {}",
                        if self.hotkey_status.ctrl_shift_scroll_active {
                            "Active"
                        } else {
                            "Unavailable"
                        }
                    ));
                    ui.label(format!(
                        "• PrintScreen Key: {}",
                        if self.hotkey_status.print_screen_active {
                            "Active"
                        } else {
                            "Claimed by Windows Snipping Tool (disable in Windows Settings → Accessibility → Keyboard)"
                        }
                    ));
                    changed |= ui
                        .checkbox(
                            &mut self.settings.use_print_screen_hotkey,
                            "Register PrintScreen hotkey on startup",
                        )
                        .changed();
                });

                ui.add_space(10.0);

                ui.group(|ui| {
                    ui.label(RichText::new("Auto-Save Library Location").strong());
                    ui.label(self.settings.library_dir.display().to_string());
                    ui.horizontal(|ui| {
                        if ui.button("Choose Folder…").clicked() {
                            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                self.settings.library_dir = dir.clone();
                                self.library = CaptureLibrary::open(dir);
                                self.thumbs = ThumbnailCache::default();
                                changed = true;
                            }
                        }
                        if ui.button("Open in Explorer").clicked() {
                            self.library.open_library_folder();
                        }
                    });
                });

                if changed {
                    self.settings.save();
                    self.set_status("Settings saved");
                }
            });
        });
    }
}

fn apply_dark_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = Color32::from_rgb(24, 27, 34);
    visuals.panel_fill = Color32::from_rgb(28, 32, 40);
    visuals.extreme_bg_color = Color32::from_rgb(18, 20, 25);
    visuals.selection.bg_fill = Color32::from_rgb(255, 190, 11);
    visuals.selection.stroke = egui::Stroke::new(1.0_f32, Color32::BLACK);
    ctx.set_visuals(visuals);
}
