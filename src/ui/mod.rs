pub mod canvas;
pub mod icons;
pub mod library_view;
pub mod theme;

use crate::capture::{
    CaptureOutcome, run_capture_session,
    screen::{copy_rgba_to_clipboard, virtual_screen_rect},
};
use crate::editor::{DocumentHistory, EditorDocument, EditorTool};
use crate::library::CaptureLibrary;
use crate::model::{AppSettings, CaptureMode, RgbaColor, ThemeMode};
use crate::platform::{
    HotkeyStatus, PlatformEvent, apply_win11_window_chrome, read_windows_accent_color,
    spawn_platform_listener, wait_for_dwm_compose,
};
use crate::ui::canvas::{CanvasInteractionState, ToolStyle, show_editor_canvas};
use crate::ui::icons::{
    Icon, fluent_filled_button, fluent_pivot_tab, fluent_tool_rail_item, fluent_toolbar_button,
};
use crate::ui::library_view::{
    LibraryAction, ThumbnailCache, show_library_grid, show_recent_tray,
};
use crate::ui::theme::{FluentPalette, configure_fluent_themes, install_windows_fonts};
use crossbeam_channel::{Receiver, Sender, unbounded};
use egui::{
    Color32, ColorImage, Margin, RichText, Stroke, TextureHandle, TextureOptions, ViewportCommand,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveTab {
    Editor,
    Library,
    Settings,
}

#[derive(Debug, Clone, Copy)]
struct StashedWindowPos {
    outer_pos: egui::Pos2,
    was_maximized: bool,
}

pub struct ScreenGrabApp {
    settings: AppSettings,
    library: CaptureLibrary,
    doc: Option<EditorDocument>,
    doc_texture: Option<TextureHandle>,
    /// Preserves per-capture Undo/Redo history across tab/capture switches for the entire app session.
    session_histories: HashMap<String, DocumentHistory>,
    thumbs: ThumbnailCache,

    active_tab: ActiveTab,
    capture_mode: CaptureMode,
    tool: EditorTool,
    style: ToolStyle,
    canvas_state: CanvasInteractionState,
    stroke_slider_snapshot_taken: bool,
    color_picker_snapshot_taken: bool,

    // Theme & Windows 11 chrome state
    system_accent: Option<[u8; 3]>,
    last_chrome_dark: Option<bool>,
    last_use_system_accent: bool,

    // Library filters
    library_search: String,
    library_mode_filter: Option<CaptureMode>,

    // Async capture & platform integration
    platform_rx: Receiver<PlatformEvent>,
    capture_tx: Sender<CaptureOutcome>,
    capture_rx: Receiver<CaptureOutcome>,
    capture_in_progress: bool,
    stashed_window: Option<StashedWindowPos>,
    hotkey_status: HotkeyStatus,

    // UI feedback
    status_message: String,
    status_time: Instant,
    show_recent_tray: bool,
}

impl ScreenGrabApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_windows_fonts(&cc.egui_ctx);

        let settings = AppSettings::load();
        let system_accent = read_windows_accent_color();
        let active_accent = if settings.use_system_accent {
            system_accent
        } else {
            None
        };
        configure_fluent_themes(&cc.egui_ctx, active_accent);
        apply_egui_theme_pref(&cc.egui_ctx, settings.theme_mode);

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

        let last_use_system_accent = settings.use_system_accent;

        let mut app = Self {
            settings,
            library,
            doc: None,
            doc_texture: None,
            session_histories: HashMap::new(),
            thumbs: ThumbnailCache::default(),
            active_tab: ActiveTab::Editor,
            capture_mode,
            tool: EditorTool::Arrow,
            style: ToolStyle::default(),
            canvas_state: CanvasInteractionState::default(),
            stroke_slider_snapshot_taken: false,
            color_picker_snapshot_taken: false,
            system_accent,
            last_chrome_dark: None,
            last_use_system_accent,
            library_search: String::new(),
            library_mode_filter: None,
            platform_rx,
            capture_tx,
            capture_rx,
            capture_in_progress: false,
            stashed_window: None,
            hotkey_status,
            status_message: "Ready • Press Ctrl+Shift+X (or PrintScreen) to capture".to_string(),
            status_time: Instant::now(),
            show_recent_tray: true,
        };

        if let Some(first_id) = app.library.entries.first().map(|e| e.meta.id.clone()) {
            app.open_library_item(&first_id);
        }
        app
    }

    fn resolve_palette(&mut self, ctx: &egui::Context) -> FluentPalette {
        apply_egui_theme_pref(ctx, self.settings.theme_mode);

        let active_accent = if self.settings.use_system_accent {
            self.system_accent
        } else {
            None
        };
        if self.last_use_system_accent != self.settings.use_system_accent {
            configure_fluent_themes(ctx, active_accent);
            self.last_use_system_accent = self.settings.use_system_accent;
            self.last_chrome_dark = None;
        }

        let is_dark = match self.settings.theme_mode {
            ThemeMode::System => ctx
                .system_theme()
                .map(|t| t == egui::Theme::Dark)
                .unwrap_or_else(|| ctx.theme() == egui::Theme::Dark),
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
        };

        let palette = FluentPalette::for_mode(is_dark, active_accent);

        if self.last_chrome_dark != Some(is_dark) {
            if apply_win11_window_chrome(
                is_dark,
                palette.caption_rgb(),
                palette.text_rgb(),
                palette.border_rgb(),
            ) {
                self.last_chrome_dark = Some(is_dark);
            }
        }

        palette
    }

    fn set_status(&mut self, msg: impl Into<String>) {
        self.status_message = msg.into();
        self.status_time = Instant::now();
    }

    fn start_capture(
        &mut self,
        ctx: &egui::Context,
        mode: CaptureMode,
        override_delay: Option<u32>,
    ) {
        if self.capture_in_progress {
            return;
        }
        let delay = override_delay.unwrap_or(self.settings.delay_seconds);

        // Temporarily exclude editor from DWM screen capture during the session
        // (reset immediately when capture finishes so taskbar previews stay crisp).
        ctx.send_viewport_cmd(ViewportCommand::ContentProtected(true));

        let is_minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        if self.settings.hide_editor_on_capture && !is_minimized {
            let was_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            let mut outer_pos = ctx
                .input(|i| i.viewport().outer_rect.map(|r| r.min))
                .unwrap_or(egui::pos2(120.0, 120.0));
            if was_maximized {
                outer_pos += egui::vec2(24.0, 24.0);
            }
            self.stashed_window = Some(StashedWindowPos {
                outer_pos,
                was_maximized,
            });

            // Move off-screen cleanly through winit (zero animation, keeps WM_PAINT & OpenGL healthy!)
            let vrect = virtual_screen_rect();
            let ppp = ctx.pixels_per_point().max(1.0);
            let offscreen = egui::pos2(
                (vrect.x - 3200) as f32 / ppp,
                (vrect.y - 3200) as f32 / ppp,
            );
            if was_maximized {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
            }
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(offscreen));
        }

        self.spawn_capture_worker(ctx, mode, delay);
    }

    fn restore_editor_window(&mut self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(ViewportCommand::ContentProtected(false));
        if let Some(stashed) = self.stashed_window.take() {
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(stashed.outer_pos));
            if stashed.was_maximized {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(true));
            }
        }
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
    }

    fn spawn_capture_worker(&mut self, ctx: &egui::Context, mode: CaptureMode, delay: u32) {
        self.capture_in_progress = true;
        let tx = self.capture_tx.clone();
        let settings = self.settings.clone();
        let ctx_clone = ctx.clone();

        std::thread::Builder::new()
            .name("screen-grab-capture-worker".to_string())
            .spawn(move || {
                wait_for_dwm_compose();
                let outcome = run_capture_session(mode, delay, &settings);
                let _ = tx.send(outcome);
                ctx_clone.request_repaint();
            })
            .ok();
    }

    fn poll_events(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.platform_rx.try_recv() {
            match ev {
                PlatformEvent::TriggerCapture {
                    mode,
                    override_delay,
                } => {
                    self.start_capture(ctx, mode, override_delay);
                }
                PlatformEvent::ShowEditor => {
                    self.restore_editor_window(ctx);
                }
                PlatformEvent::Quit => {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }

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
                            self.stash_current_doc_history();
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
                    self.restore_editor_window(ctx);
                }
                CaptureOutcome::Cancelled => {
                    self.set_status("Capture cancelled");
                    self.restore_editor_window(ctx);
                }
                CaptureOutcome::Error(err) => {
                    self.set_status(format!("Capture error: {err}"));
                    self.restore_editor_window(ctx);
                }
            }
        }
    }

    fn stash_current_doc_history(&mut self) {
        self.persist_current_document();
        if let Some(ref mut old_doc) = self.doc {
            let hist = old_doc.take_history();
            if !hist.undo_stack.is_empty() || !hist.redo_stack.is_empty() {
                self.session_histories
                    .insert(old_doc.capture_id.clone(), hist);
            }
        }
    }

    fn open_library_item(&mut self, id: &str) {
        if self.doc.as_ref().is_some_and(|d| d.capture_id == id) {
            self.active_tab = ActiveTab::Editor;
            return;
        }
        let Some(entry) = self.library.entries.iter().find(|e| e.meta.id == id).cloned() else {
            return;
        };
        self.stash_current_doc_history();
        match self.library.load_image(id) {
            Ok(img) => {
                let mut new_doc = EditorDocument::new(
                    entry.meta.id.clone(),
                    entry.meta.source_title,
                    img,
                    entry.meta.annotations,
                );
                if let Some(hist) = self.session_histories.remove(&entry.meta.id) {
                    new_doc.restore_history(hist);
                }
                self.doc = Some(new_doc);
                self.doc_texture = None;
                self.canvas_state = CanvasInteractionState::default();
                self.active_tab = ActiveTab::Editor;
            }
            Err(e) => self.set_status(format!("Failed to open capture: {e}")),
        }
    }

    fn persist_current_document(&mut self) {
        if let Some(ref mut doc) = self.doc {
            if doc.image_dirty {
                let preview = doc.flattened_image();
                let id = doc.capture_id.clone();
                if self
                    .library
                    .replace_base_image(&id, &doc.base_image, &doc.annotations, Some(&preview))
                    .is_ok()
                {
                    doc.image_dirty = false;
                    doc.dirty = false;
                    self.thumbs.invalidate(&id);
                }
            } else if doc.dirty {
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

    fn perform_undo(&mut self) {
        let res = self.doc.as_mut().and_then(|d| d.undo());
        if let Some(outcome) = res {
            self.canvas_state.editing_text_id = None;
            self.canvas_state.text_edit_snapshot_taken = false;
            self.canvas_state.crop_rect = None;
            if outcome.image_changed {
                self.canvas_state.fit_requested = true;
            }
            self.persist_current_document();
            if outcome.image_changed {
                if let Some(ref d) = self.doc {
                    self.set_status(format!(
                        "Undo crop • Restored {}×{}",
                        d.base_image.width(),
                        d.base_image.height()
                    ));
                }
            } else {
                self.set_status("Undo");
            }
        }
    }

    fn perform_redo(&mut self) {
        let res = self.doc.as_mut().and_then(|d| d.redo());
        if let Some(outcome) = res {
            self.canvas_state.editing_text_id = None;
            self.canvas_state.text_edit_snapshot_taken = false;
            self.canvas_state.crop_rect = None;
            if outcome.image_changed {
                self.canvas_state.fit_requested = true;
            }
            self.persist_current_document();
            if outcome.image_changed {
                if let Some(ref d) = self.doc {
                    self.set_status(format!(
                        "Redo crop • {}×{}",
                        d.base_image.width(),
                        d.base_image.height()
                    ));
                }
            } else {
                self.set_status("Redo");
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
                self.session_histories.remove(&id);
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

        let mut do_undo = false;
        let mut do_redo = false;
        let mut do_copy = false;
        let mut do_export = false;

        ctx.input(|i| {
            if i.modifiers.ctrl && i.key_pressed(egui::Key::C) && !typing_text {
                do_copy = true;
            }
            if i.modifiers.ctrl && i.key_pressed(egui::Key::S) {
                do_export = true;
            }
            if i.modifiers.ctrl && i.key_pressed(egui::Key::Z) && !typing_text {
                if i.modifiers.shift {
                    do_redo = true;
                } else {
                    do_undo = true;
                }
            }
            if i.modifiers.ctrl && i.key_pressed(egui::Key::Y) && !typing_text {
                do_redo = true;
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
                            self.canvas_state.text_edit_snapshot_taken = false;
                        }
                    }
                }
            }
        });

        if do_copy {
            self.copy_current_to_clipboard();
        }
        if do_export {
            self.export_current_as();
        }
        if do_undo {
            self.perform_undo();
        }
        if do_redo {
            self.perform_redo();
        }

        self.persist_current_document();
    }
}

impl eframe::App for ScreenGrabApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let palette = self.resolve_palette(ctx);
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

        // 1. TOP FLUENT COMMAND BAR (blends seamlessly with the Windows 11 DWM titlebar)
        egui::TopBottomPanel::top("top_header_bar")
            .exact_height(52.0)
            .frame(
                egui::Frame::NONE
                    .fill(palette.bg_window)
                    .inner_margin(Margin::symmetric(12, 8))
                    .stroke(Stroke::new(1.0_f32, palette.border_subtle)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;

                    if fluent_filled_button(
                        ui,
                        Some(Icon::Capture),
                        "Capture",
                        palette.capture_fill,
                        palette.capture_hover,
                        Color32::WHITE,
                        !self.capture_in_progress,
                    )
                    .on_hover_text("Start capture (Ctrl+Shift+X or PrintScreen)")
                    .clicked()
                    {
                        self.start_capture(ctx, self.capture_mode, None);
                    }

                    // Capture Mode selector
                    egui::ComboBox::from_id_salt("capture_mode_combo")
                        .selected_text(self.capture_mode.label())
                        .width(106.0)
                        .show_ui(ui, |ui| {
                            for m in CaptureMode::all() {
                                if ui
                                    .selectable_value(&mut self.capture_mode, m, m.label())
                                    .changed()
                                {
                                    self.settings.default_mode = m;
                                    self.settings.save();
                                }
                            }
                        });

                    // Capture Delay selector
                    let delay_label = if self.settings.delay_seconds == 0 {
                        "No Delay".to_string()
                    } else {
                        format!("{}s Delay", self.settings.delay_seconds)
                    };
                    egui::ComboBox::from_id_salt("capture_delay_combo")
                        .selected_text(delay_label)
                        .width(88.0)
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

                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(6.0);

                    // Windows 11 Fluent pivot tabs
                    if fluent_pivot_tab(
                        ui,
                        &palette,
                        "Editor",
                        self.active_tab == ActiveTab::Editor,
                    )
                    .clicked()
                    {
                        self.active_tab = ActiveTab::Editor;
                    }
                    let lib_lbl = format!("Library ({})", self.library.entries.len());
                    if fluent_pivot_tab(
                        ui,
                        &palette,
                        &lib_lbl,
                        self.active_tab == ActiveTab::Library,
                    )
                    .clicked()
                    {
                        self.active_tab = ActiveTab::Library;
                    }
                    if fluent_pivot_tab(
                        ui,
                        &palette,
                        "Settings",
                        self.active_tab == ActiveTab::Settings,
                    )
                    .clicked()
                    {
                        self.active_tab = ActiveTab::Settings;
                    }

                    // Right-side Fluent actions
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let has_doc = self.doc.is_some();

                        if fluent_filled_button(
                            ui,
                            Some(Icon::Copy),
                            "Copy",
                            palette.accent,
                            palette.accent_hover,
                            palette.on_accent,
                            has_doc,
                        )
                        .on_hover_text("Copy annotated image to clipboard (Ctrl+C)")
                        .clicked()
                        {
                            self.copy_current_to_clipboard();
                        }

                        if fluent_toolbar_button(
                            ui,
                            &palette,
                            Some(Icon::Save),
                            "Save As…",
                            has_doc,
                        )
                        .on_hover_text("Export image to file (Ctrl+S)")
                        .clicked()
                        {
                            self.export_current_as();
                        }

                        let (can_undo, can_redo) = self
                            .doc
                            .as_ref()
                            .map(|d| (!d.undo_stack.is_empty(), !d.redo_stack.is_empty()))
                            .unwrap_or((false, false));

                        if has_doc {
                            ui.separator();
                            let redo_clicked =
                                fluent_toolbar_button(ui, &palette, Some(Icon::Redo), "", can_redo)
                                    .on_hover_text("Redo (Ctrl+Y)")
                                    .clicked();
                            let undo_clicked =
                                fluent_toolbar_button(ui, &palette, Some(Icon::Undo), "", can_undo)
                                    .on_hover_text("Undo (Ctrl+Z)")
                                    .clicked();
                            if undo_clicked {
                                self.perform_undo();
                            }
                            if redo_clicked {
                                self.perform_redo();
                            }
                        }
                    });
                });
            });

        // 2. BOTTOM STATUS BAR (high-contrast legible metadata + crisp chevron toggle)
        egui::TopBottomPanel::bottom("status_bar")
            .exact_height(30.0)
            .frame(
                egui::Frame::NONE
                    .fill(palette.bg_window)
                    .inner_margin(Margin::symmetric(12, 4))
                    .stroke(Stroke::new(1.0_f32, palette.border_subtle)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(
                        RichText::new(&self.status_message)
                            .size(12.0)
                            .color(palette.text_secondary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.active_tab == ActiveTab::Editor {
                            let (ic, lbl) = if self.show_recent_tray {
                                (Icon::ChevronDown, "Hide Tray")
                            } else {
                                (Icon::ChevronUp, "Recent Tray")
                            };
                            if fluent_toolbar_button(ui, &palette, Some(ic), lbl, true).clicked() {
                                self.show_recent_tray = !self.show_recent_tray;
                            }
                        }
                        if let Some(ref doc) = self.doc {
                            ui.label(
                                RichText::new(format!(
                                    "{}×{} px   •   {}%   •   {}",
                                    doc.base_image.width(),
                                    doc.base_image.height(),
                                    (self.canvas_state.zoom * 100.0).round() as i32,
                                    doc.source_title
                                ))
                                .size(12.0)
                                .color(palette.text_secondary),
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
                .exact_height(152.0)
                .frame(
                    egui::Frame::NONE
                        .fill(palette.bg_surface)
                        .inner_margin(Margin::symmetric(12, 8))
                        .stroke(Stroke::new(1.0_f32, palette.border_subtle)),
                )
                .show(ctx, |ui| {
                    tray_action = show_recent_tray(
                        ui,
                        &self.library,
                        &mut self.thumbs,
                        active_id.as_deref(),
                        &palette,
                    );
                });
            if let Some(act) = tray_action {
                self.handle_library_action(act);
            }
        }

        // 4. MAIN WORKSPACE CONTENT
        match self.active_tab {
            ActiveTab::Editor => self.show_editor_view(ctx, &palette),
            ActiveTab::Library => {
                let active_id = self.doc.as_ref().map(|d| d.capture_id.clone());
                let mut lib_action = None;
                egui::CentralPanel::default()
                    .frame(
                        egui::Frame::NONE
                            .fill(palette.bg_surface)
                            .inner_margin(Margin::same(16)),
                    )
                    .show(ctx, |ui| {
                        lib_action = show_library_grid(
                            ui,
                            &self.library,
                            &mut self.thumbs,
                            &mut self.library_search,
                            &mut self.library_mode_filter,
                            active_id.as_deref(),
                            &palette,
                        );
                    });
                if let Some(act) = lib_action {
                    self.handle_library_action(act);
                }
            }
            ActiveTab::Settings => self.show_settings_view(ctx, &palette),
        }
    }
}

impl ScreenGrabApp {
    fn show_editor_view(&mut self, ctx: &egui::Context, palette: &FluentPalette) {
        // Left Windows 11 Fluent Tool Rail
        egui::SidePanel::left("editor_tool_palette")
            .exact_width(124.0)
            .resizable(false)
            .frame(
                egui::Frame::NONE
                    .fill(palette.bg_window)
                    .inner_margin(Margin::symmetric(8, 10))
                    .stroke(Stroke::new(1.0_f32, palette.border_subtle)),
            )
            .show(ctx, |ui| {
                ui.label(
                    RichText::new("TOOLS")
                        .size(11.0)
                        .strong()
                        .color(palette.text_secondary),
                );
                ui.add_space(6.0);
                ui.spacing_mut().item_spacing.y = 3.0;

                for t in EditorTool::all() {
                    let selected = self.tool == t;
                    if fluent_tool_rail_item(
                        ui,
                        palette,
                        Icon::for_tool(t),
                        t.short_name(),
                        t.label(),
                        selected,
                    )
                    .clicked()
                    {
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

        // Elevated Tool Properties Bar
        egui::TopBottomPanel::top("editor_props_bar")
            .exact_height(44.0)
            .frame(
                egui::Frame::NONE
                    .fill(palette.bg_surface)
                    .inner_margin(Margin::symmetric(12, 6))
                    .stroke(Stroke::new(1.0_f32, palette.border_subtle)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(
                        RichText::new("Color")
                            .size(12.5)
                            .color(palette.text_secondary),
                    );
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
                            ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::click());
                        ui.painter()
                            .circle_filled(rect.center(), 8.5, preset.to_egui());
                        // Subtle border so White swatch is clear in Light mode and Black in Dark
                        ui.painter().circle_stroke(
                            rect.center(),
                            8.5,
                            Stroke::new(1.0_f32, palette.border_strong),
                        );
                        if is_curr {
                            ui.painter().circle_stroke(
                                rect.center(),
                                10.5,
                                Stroke::new(2.0_f32, palette.accent),
                            );
                        }
                        if resp.clicked() {
                            self.style.color = preset;
                            if let Some(ref mut doc) = self.doc {
                                doc.set_selected_color(preset, true);
                            }
                            self.persist_current_document();
                        }
                    }

                    // Custom RGB color picker (one undo snapshot per gesture)
                    let mut custom_c = self.style.color.to_egui();
                    let color_resp = ui.color_edit_button_srgba(&mut custom_c);
                    if color_resp.changed() {
                        let picked = RgbaColor::from_egui(custom_c);
                        self.style.color = picked;
                        if let Some(ref mut doc) = self.doc {
                            let push = !self.color_picker_snapshot_taken;
                            if doc.set_selected_color(picked, push) && push {
                                self.color_picker_snapshot_taken = true;
                            }
                        }
                    } else if !color_resp.has_focus() && !ui.ctx().is_pointer_over_area() {
                        self.color_picker_snapshot_taken = false;
                    }

                    ui.separator();
                    ui.label(
                        RichText::new("Size")
                            .size(12.5)
                            .color(palette.text_secondary),
                    );
                    let slider_resp = ui.add(
                        egui::Slider::new(&mut self.style.stroke_width, 1.0..=16.0)
                            .show_value(true)
                            .fixed_decimals(0),
                    );
                    if slider_resp.drag_started() {
                        self.stroke_slider_snapshot_taken = false;
                    }
                    if slider_resp.changed() {
                        if let Some(ref mut doc) = self.doc {
                            let push = !self.stroke_slider_snapshot_taken;
                            if doc.set_selected_stroke_width(self.style.stroke_width, push) && push
                            {
                                self.stroke_slider_snapshot_taken = true;
                            }
                        }
                    }
                    if slider_resp.drag_stopped() {
                        self.stroke_slider_snapshot_taken = false;
                        self.persist_current_document();
                    }

                    if matches!(self.tool, EditorTool::Rect | EditorTool::Ellipse) {
                        ui.separator();
                        ui.checkbox(&mut self.style.filled, "Fill");
                    }

                    if self.tool == EditorTool::Text {
                        ui.separator();
                        ui.label(
                            RichText::new("Font")
                                .size(12.5)
                                .color(palette.text_secondary),
                        );
                        ui.add(
                            egui::DragValue::new(&mut self.style.font_size)
                                .range(10.0..=72.0)
                                .speed(1.0),
                        );
                        ui.checkbox(&mut self.style.text_bg_fill, "Backdrop");
                    }

                    if self.tool == EditorTool::Blur {
                        ui.separator();
                        ui.label(
                            RichText::new("Block")
                                .size(12.5)
                                .color(palette.text_secondary),
                        );
                        ui.add(
                            egui::DragValue::new(&mut self.style.blur_block_size)
                                .range(4..=32)
                                .speed(1.0),
                        );
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if fluent_toolbar_button(ui, palette, Some(Icon::Fit), "Fit", true)
                            .on_hover_text("Fit to window (Ctrl+0)")
                            .clicked()
                        {
                            self.canvas_state.fit_requested = true;
                        }
                        if fluent_toolbar_button(ui, palette, None, "100%", true)
                            .on_hover_text("Actual size (Ctrl+1)")
                            .clicked()
                        {
                            self.canvas_state.zoom = 1.0;
                            self.canvas_state.pan = egui::Vec2::ZERO;
                        }
                        if fluent_toolbar_button(ui, palette, Some(Icon::ZoomIn), "", true)
                            .on_hover_text("Zoom in")
                            .clicked()
                        {
                            self.canvas_state.zoom = (self.canvas_state.zoom * 1.25).min(8.0);
                        }
                        if fluent_toolbar_button(ui, palette, Some(Icon::ZoomOut), "", true)
                            .on_hover_text("Zoom out")
                            .clicked()
                        {
                            self.canvas_state.zoom = (self.canvas_state.zoom / 1.25).max(0.05);
                        }

                        if self.doc.as_ref().and_then(|d| d.selected_id).is_some() {
                            ui.separator();
                            if fluent_toolbar_button(
                                ui,
                                palette,
                                Some(Icon::Trash),
                                "Delete",
                                true,
                            )
                            .on_hover_text("Delete selected annotation (Del)")
                            .clicked()
                            {
                                if let Some(ref mut d) = self.doc {
                                    d.delete_selected();
                                }
                                self.persist_current_document();
                            }
                        }
                    });
                });
            });

        // Main Interactive Studio Canvas
        let mut annotations_changed = false;
        let mut crop_applied = false;
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(palette.bg_canvas))
            .show(ctx, |ui| {
                if let (Some(doc), Some(tex)) = (self.doc.as_mut(), self.doc_texture.as_ref()) {
                    let res = show_editor_canvas(
                        ui,
                        doc,
                        tex,
                        self.tool,
                        &self.style,
                        &mut self.canvas_state,
                        palette,
                    );
                    annotations_changed = res.annotations_changed;
                    crop_applied = res.crop_applied;
                } else {
                    ui.centered_and_justified(|ui| {
                        egui::Frame::NONE
                            .fill(palette.bg_card)
                            .stroke(Stroke::new(1.0_f32, palette.border_subtle))
                            .corner_radius(12.0)
                            .inner_margin(Margin::same(28))
                            .show(ui, |ui| {
                                ui.set_max_width(440.0);
                                ui.vertical_centered(|ui| {
                                    ui.label(
                                        RichText::new("ScreenGrab")
                                            .size(26.0)
                                            .strong()
                                            .color(palette.text_primary),
                                    );
                                    ui.add_space(6.0);
                                    ui.label(
                                        RichText::new(
                                            "Fast native Windows screen capture, scrolling stitcher & editor",
                                        )
                                        .size(13.5)
                                        .color(palette.text_secondary),
                                    );
                                    ui.add_space(18.0);
                                    ui.label(
                                        RichText::new("Ctrl+Shift+X  (or PrintScreen)  —  All-in-One Capture")
                                            .size(13.0)
                                            .color(palette.text_primary),
                                    );
                                    ui.label(
                                        RichText::new("Ctrl+Shift+L  —  Scrolling Region Capture")
                                            .size(13.0)
                                            .color(palette.text_primary),
                                    );
                                    ui.add_space(20.0);
                                    if fluent_filled_button(
                                        ui,
                                        Some(Icon::Capture),
                                        "Start Capture",
                                        palette.accent,
                                        palette.accent_hover,
                                        palette.on_accent,
                                        true,
                                    )
                                    .clicked()
                                    {
                                        self.start_capture(ctx, self.capture_mode, None);
                                    }
                                });
                            });
                    });
                }
            });

        if crop_applied {
            self.persist_current_document();
            if let Some(ref doc) = self.doc {
                let msg = format!(
                    "Cropped to {}×{} • Saved to library (Ctrl+Z to undo)",
                    doc.base_image.width(),
                    doc.base_image.height()
                );
                self.set_status(msg);
            }
        } else if annotations_changed {
            self.persist_current_document();
        }
    }

    fn show_settings_view(&mut self, ctx: &egui::Context, palette: &FluentPalette) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(palette.bg_surface)
                    .inner_margin(Margin::same(20)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.set_max_width(720.0);
                    ui.label(
                        RichText::new("Settings")
                            .size(22.0)
                            .strong()
                            .color(palette.text_primary),
                    );
                    ui.add_space(12.0);

                    let mut changed = false;

                    // Appearance Card
                    fluent_settings_card(ui, palette, "Appearance", |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("App theme:")
                                    .size(13.5)
                                    .color(palette.text_primary),
                            );
                            ui.add_space(8.0);
                            for mode in ThemeMode::all() {
                                if ui
                                    .selectable_value(
                                        &mut self.settings.theme_mode,
                                        mode,
                                        mode.label(),
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                            }
                        });
                        ui.add_space(4.0);
                        changed |= ui
                            .checkbox(
                                &mut self.settings.use_system_accent,
                                "Match Windows 11 accent color",
                            )
                            .changed();
                    });

                    ui.add_space(12.0);

                    // Capture Behavior Card
                    fluent_settings_card(ui, palette, "Capture Behavior", |ui| {
                        changed |= ui
                            .checkbox(
                                &mut self.settings.auto_copy_to_clipboard,
                                "Automatically copy every new capture to clipboard",
                            )
                            .changed();
                        changed |= ui
                            .checkbox(
                                &mut self.settings.hide_editor_on_capture,
                                "Move editor off-screen during capture (always excluded from screenshots)",
                            )
                            .changed();
                        changed |= ui
                            .checkbox(
                                &mut self.settings.show_magnifier,
                                "Show 4× pixel magnifier loupe in capture overlay",
                            )
                            .changed();
                    });

                    ui.add_space(12.0);

                    // Scrolling Capture Card
                    fluent_settings_card(ui, palette, "Scrolling Capture Tuning", |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Scroll settle delay (ms):");
                            changed |= ui
                                .add(egui::Slider::new(
                                    &mut self.settings.scroll_step_delay_ms,
                                    80..=500,
                                ))
                                .changed();
                        });
                        ui.horizontal(|ui| {
                            ui.label("Wheel clicks per step:");
                            changed |= ui
                                .add(egui::Slider::new(
                                    &mut self.settings.scroll_wheel_clicks,
                                    1..=10,
                                ))
                                .changed();
                        });
                        ui.horizontal(|ui| {
                            ui.label("Max frames per scroll capture:");
                            changed |= ui
                                .add(egui::Slider::new(
                                    &mut self.settings.scroll_max_frames,
                                    5..=100,
                                ))
                                .changed();
                        });
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("Tip: Press Esc at any time during a scrolling capture to stop early and stitch what was captured so far.")
                                .size(12.0)
                                .color(palette.text_secondary),
                        );
                    });

                    ui.add_space(12.0);

                    // Global Hotkeys Card
                    fluent_settings_card(ui, palette, "Global Hotkeys", |ui| {
                        ui.label(format!(
                            "Ctrl+Shift+X (All-in-One Capture):  {}",
                            if self.hotkey_status.ctrl_shift_x_active {
                                "Active"
                            } else {
                                "Unavailable (claimed by another app)"
                            }
                        ));
                        ui.label(format!(
                            "Ctrl+Shift+L (Scrolling Capture):  {}",
                            if self.hotkey_status.ctrl_shift_scroll_active {
                                "Active"
                            } else {
                                "Unavailable"
                            }
                        ));
                        ui.label(format!(
                            "PrintScreen Key:  {}",
                            if self.hotkey_status.print_screen_active {
                                "Active"
                            } else {
                                "Claimed by Windows Snipping Tool (disable in Windows Settings → Accessibility → Keyboard)"
                            }
                        ));
                        ui.add_space(4.0);
                        changed |= ui
                            .checkbox(
                                &mut self.settings.use_print_screen_hotkey,
                                "Register PrintScreen hotkey on startup",
                            )
                            .changed();
                    });

                    ui.add_space(12.0);

                    // Library Folder Card
                    fluent_settings_card(ui, palette, "Auto-Save Library Location", |ui| {
                        ui.label(
                            RichText::new(self.settings.library_dir.display().to_string())
                                .color(palette.text_secondary)
                                .monospace(),
                        );
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if ui.button("Choose Folder…").clicked() {
                                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                    self.settings.library_dir = dir.clone();
                                    self.library = CaptureLibrary::open(dir);
                                    self.thumbs = ThumbnailCache::default();
                                    changed = true;
                                }
                            }
                            if fluent_toolbar_button(
                                ui,
                                palette,
                                Some(Icon::Folder),
                                "Open in Explorer",
                                true,
                            )
                            .clicked()
                            {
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

fn fluent_settings_card(
    ui: &mut egui::Ui,
    palette: &FluentPalette,
    title: &str,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::NONE
        .fill(palette.bg_card)
        .stroke(Stroke::new(1.0_f32, palette.border_subtle))
        .corner_radius(8.0)
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                RichText::new(title)
                    .size(14.5)
                    .strong()
                    .color(palette.text_primary),
            );
            ui.add_space(8.0);
            add_contents(ui);
        });
}

fn apply_egui_theme_pref(ctx: &egui::Context, mode: ThemeMode) {
    let pref = match mode {
        ThemeMode::System => egui::ThemePreference::System,
        ThemeMode::Light => egui::ThemePreference::Light,
        ThemeMode::Dark => egui::ThemePreference::Dark,
    };
    ctx.set_theme(pref);
}
