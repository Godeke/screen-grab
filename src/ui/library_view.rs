use crate::library::CaptureLibrary;
use crate::model::CaptureMode;
use egui::{Color32, ColorImage, RichText, Stroke, TextureHandle, TextureOptions, Vec2};
use std::collections::HashMap;

pub enum LibraryAction {
    Open(String),
    Copy(String),
    Reveal(String),
    Delete(String),
}

pub struct ThumbnailCache {
    textures: HashMap<String, TextureHandle>,
}

impl Default for ThumbnailCache {
    fn default() -> Self {
        Self {
            textures: HashMap::new(),
        }
    }
}

impl ThumbnailCache {
    pub fn invalidate(&mut self, id: &str) {
        self.textures.remove(id);
    }

    pub fn get_or_load(
        &mut self,
        ctx: &egui::Context,
        library: &CaptureLibrary,
        id: &str,
    ) -> Option<&TextureHandle> {
        if !self.textures.contains_key(id) {
            if let Some(rgba) = library.load_thumbnail(id) {
                let size = [rgba.width() as usize, rgba.height() as usize];
                let color_img = ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                let handle = ctx.load_texture(
                    format!("thumb_{id}"),
                    color_img,
                    TextureOptions::LINEAR,
                );
                self.textures.insert(id.to_string(), handle);
            }
        }
        self.textures.get(id)
    }
}

/// Snagit-style bottom horizontal Recent Captures filmstrip tray.
pub fn show_recent_tray(
    ui: &mut egui::Ui,
    library: &CaptureLibrary,
    thumbs: &mut ThumbnailCache,
    active_id: Option<&str>,
) -> Option<LibraryAction> {
    let mut action = None;

    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("Recent Captures ({})", library.entries.len()))
                .strong()
                .size(12.5)
                .color(Color32::from_rgb(190, 198, 212)),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .small_button("Open Folder")
                .on_hover_text("Open auto-saved captures folder in Explorer")
                .clicked()
            {
                library.open_library_folder();
            }
        });
    });

    if library.entries.is_empty() {
        ui.centered_and_justified(|ui| {
            ui.label(
                RichText::new("No captures yet — click Capture or press Ctrl+Shift+X")
                    .color(Color32::from_rgb(130, 138, 152)),
            );
        });
        return None;
    }

    egui::ScrollArea::horizontal()
        .id_salt("recent_captures_filmstrip")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for entry in library.entries.iter().take(40) {
                    let is_active = active_id == Some(entry.meta.id.as_str());
                    let border = if is_active {
                        Stroke::new(2.0_f32, Color32::from_rgb(255, 190, 11))
                    } else {
                        Stroke::new(1.0_f32, Color32::from_rgb(52, 58, 70))
                    };
                    let fill = if is_active {
                        Color32::from_rgb(38, 42, 52)
                    } else {
                        Color32::from_rgb(26, 29, 36)
                    };

                    let frame_resp = egui::Frame::NONE
                        .fill(fill)
                        .stroke(border)
                        .corner_radius(6.0)
                        .inner_margin(4.0)
                        .show(ui, |ui| {
                            ui.set_width(136.0);
                            ui.set_height(96.0);
                            ui.vertical_centered(|ui| {
                                if let Some(tex) =
                                    thumbs.get_or_load(ui.ctx(), library, &entry.meta.id)
                                {
                                    let sz = fit_size(tex.size_vec2(), Vec2::new(128.0, 66.0));
                                    ui.add(egui::Image::new(tex).fit_to_exact_size(sz));
                                } else {
                                    ui.allocate_space(Vec2::new(128.0, 66.0));
                                }
                                ui.add_space(2.0);
                                let time_str = entry.meta.created_at.format("%H:%M:%S").to_string();
                                let subtitle = format!(
                                    "{} • {}×{}",
                                    time_str, entry.meta.width, entry.meta.height
                                );
                                ui.label(
                                    RichText::new(subtitle)
                                        .size(10.5)
                                        .color(Color32::from_rgb(175, 182, 196)),
                                );
                            });
                        })
                        .response
                        .interact(egui::Sense::click());

                    if frame_resp.clicked() {
                        action = Some(LibraryAction::Open(entry.meta.id.clone()));
                    }
                    frame_resp.context_menu(|ui| {
                        if ui.button("Open in Editor").clicked() {
                            action = Some(LibraryAction::Open(entry.meta.id.clone()));
                            ui.close_menu();
                        }
                        if ui.button("Copy to Clipboard").clicked() {
                            action = Some(LibraryAction::Copy(entry.meta.id.clone()));
                            ui.close_menu();
                        }
                        if ui.button("Reveal in Explorer").clicked() {
                            action = Some(LibraryAction::Reveal(entry.meta.id.clone()));
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui
                            .button(RichText::new("Delete").color(Color32::from_rgb(239, 68, 68)))
                            .clicked()
                        {
                            action = Some(LibraryAction::Delete(entry.meta.id.clone()));
                            ui.close_menu();
                        }
                    });
                    frame_resp.on_hover_text(format!(
                        "{}\n{} • {}×{}\n{}",
                        entry.meta.source_title,
                        entry.meta.mode.label(),
                        entry.meta.width,
                        entry.meta.height,
                        entry.meta.created_at.format("%Y-%m-%d %H:%M:%S")
                    ));
                }
            });
        });

    action
}

/// Full-page searchable and filterable Capture Library grid view.
pub fn show_library_grid(
    ui: &mut egui::Ui,
    library: &CaptureLibrary,
    thumbs: &mut ThumbnailCache,
    search_query: &mut String,
    mode_filter: &mut Option<CaptureMode>,
    active_id: Option<&str>,
) -> Option<LibraryAction> {
    let mut action = None;

    ui.horizontal(|ui| {
        ui.heading("Capture Library");
        ui.add_space(12.0);
        ui.add(
            egui::TextEdit::singleline(search_query)
                .desired_width(240.0)
                .hint_text("Filter by window title or date…"),
        );
        ui.add_space(8.0);
        if ui
            .selectable_label(mode_filter.is_none(), "All")
            .clicked()
        {
            *mode_filter = None;
        }
        for mode in [
            CaptureMode::FullScreen,
            CaptureMode::Window,
            CaptureMode::Region,
            CaptureMode::Scrolling,
        ] {
            if ui
                .selectable_label(*mode_filter == Some(mode), mode.label())
                .clicked()
            {
                *mode_filter = Some(mode);
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Open Library Folder").clicked() {
                library.open_library_folder();
            }
        });
    });

    ui.separator();

    let query_lower = search_query.trim().to_lowercase();
    let filtered: Vec<_> = library
        .entries
        .iter()
        .filter(|e| {
            if let Some(mf) = mode_filter {
                if e.meta.mode != *mf {
                    return false;
                }
            }
            if !query_lower.is_empty() {
                let hay = format!(
                    "{} {} {}",
                    e.meta.source_title.to_lowercase(),
                    e.meta.created_at.format("%Y-%m-%d %H:%M"),
                    e.meta.mode.label().to_lowercase()
                );
                if !hay.contains(&query_lower) {
                    return false;
                }
            }
            true
        })
        .collect();

    if filtered.is_empty() {
        ui.centered_and_justified(|ui| {
            ui.label(
                RichText::new("No matching captures in library.")
                    .size(15.0)
                    .color(Color32::from_rgb(140, 148, 162)),
            );
        });
        return None;
    }

    let card_w = 248.0;
    let avail_w = ui.available_width().max(card_w);
    let cols = ((avail_w / (card_w + 12.0)).floor() as usize).max(1);

    egui::ScrollArea::vertical()
        .id_salt("library_grid_scroll")
        .show(ui, |ui| {
            egui::Grid::new("library_cards_grid")
                .spacing([12.0, 12.0])
                .show(ui, |ui| {
                    for (idx, entry) in filtered.iter().enumerate() {
                        let is_active = active_id == Some(entry.meta.id.as_str());
                        let stroke = if is_active {
                            Stroke::new(2.0_f32, Color32::from_rgb(255, 190, 11))
                        } else {
                            Stroke::new(1.0_f32, Color32::from_rgb(50, 56, 68))
                        };

                        egui::Frame::NONE
                            .fill(Color32::from_rgb(26, 30, 38))
                            .stroke(stroke)
                            .corner_radius(8.0)
                            .inner_margin(8.0)
                            .show(ui, |ui| {
                                ui.set_width(card_w - 16.0);
                                ui.vertical(|ui| {
                                    let thumb_area = ui
                                        .allocate_ui(Vec2::new(card_w - 16.0, 132.0), |ui| {
                                            ui.centered_and_justified(|ui| {
                                                if let Some(tex) = thumbs.get_or_load(
                                                    ui.ctx(),
                                                    library,
                                                    &entry.meta.id,
                                                ) {
                                                    let sz = fit_size(
                                                        tex.size_vec2(),
                                                        Vec2::new(card_w - 20.0, 128.0),
                                                    );
                                                    ui.add(
                                                        egui::Image::new(tex)
                                                            .fit_to_exact_size(sz)
                                                            .sense(egui::Sense::click()),
                                                    )
                                                } else {
                                                    ui.label("Loading…")
                                                }
                                            })
                                            .inner
                                        })
                                        .inner;

                                    if thumb_area.clicked() {
                                        action = Some(LibraryAction::Open(entry.meta.id.clone()));
                                    }

                                    ui.add_space(6.0);
                                    let title = truncate_text(&entry.meta.source_title, 28);
                                    ui.label(RichText::new(title).strong().size(13.0));
                                    ui.label(
                                        RichText::new(format!(
                                            "{} • {}×{} • {}",
                                            entry.meta.mode.label(),
                                            entry.meta.width,
                                            entry.meta.height,
                                            entry.meta.created_at.format("%b %d, %H:%M")
                                        ))
                                        .size(11.0)
                                        .color(Color32::from_rgb(156, 163, 175)),
                                    );
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        if ui.small_button("Edit").clicked() {
                                            action =
                                                Some(LibraryAction::Open(entry.meta.id.clone()));
                                        }
                                        if ui.small_button("Copy").clicked() {
                                            action =
                                                Some(LibraryAction::Copy(entry.meta.id.clone()));
                                        }
                                        if ui.small_button("Folder").clicked() {
                                            action =
                                                Some(LibraryAction::Reveal(entry.meta.id.clone()));
                                        }
                                        if ui
                                            .small_button(
                                                RichText::new("Del")
                                                    .color(Color32::from_rgb(239, 68, 68)),
                                            )
                                            .clicked()
                                        {
                                            action =
                                                Some(LibraryAction::Delete(entry.meta.id.clone()));
                                        }
                                    });
                                });
                            });

                        if (idx + 1) % cols == 0 {
                            ui.end_row();
                        }
                    }
                });
        });

    action
}

fn fit_size(src: Vec2, max: Vec2) -> Vec2 {
    if src.x <= 0.0 || src.y <= 0.0 {
        return max;
    }
    let s = (max.x / src.x).min(max.y / src.y).min(1.0);
    Vec2::new((src.x * s).max(1.0), (src.y * s).max(1.0))
}

fn truncate_text(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}
