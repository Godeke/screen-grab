use crate::library::CaptureLibrary;
use crate::model::CaptureMode;
use crate::ui::icons::{Icon, fluent_toolbar_button};
use crate::ui::theme::FluentPalette;
use egui::{ColorImage, RichText, Stroke, TextureHandle, TextureOptions, Vec2};
use std::collections::HashMap;

pub enum LibraryAction {
    Open(String),
    Copy(String),
    Reveal(String),
    Delete(String),
}

#[derive(Default)]
pub struct ThumbnailCache {
    textures: HashMap<String, TextureHandle>,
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
                let handle =
                    ctx.load_texture(format!("thumb_{id}"), color_img, TextureOptions::LINEAR);
                self.textures.insert(id.to_string(), handle);
            }
        }
        self.textures.get(id)
    }
}

/// Windows 11 Fluent Recent Captures bottom filmstrip tray.
pub fn show_recent_tray(
    ui: &mut egui::Ui,
    library: &CaptureLibrary,
    thumbs: &mut ThumbnailCache,
    active_id: Option<&str>,
    palette: &FluentPalette,
) -> Option<LibraryAction> {
    let mut action = None;

    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("Recent Captures ({})", library.entries.len()))
                .strong()
                .size(13.0)
                .color(palette.text_primary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if fluent_toolbar_button(ui, palette, Some(Icon::Folder), "Open Folder", true)
                .on_hover_text("Open auto-saved captures folder in File Explorer")
                .clicked()
            {
                library.open_library_folder();
            }
        });
    });

    ui.add_space(4.0);

    if library.entries.is_empty() {
        ui.centered_and_justified(|ui| {
            ui.label(
                RichText::new("No captures yet — click Capture or press Ctrl+Shift+X")
                    .size(13.0)
                    .color(palette.text_secondary),
            );
        });
        return None;
    }

    egui::ScrollArea::horizontal()
        .id_salt("recent_captures_filmstrip")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                for entry in library.entries.iter().take(40) {
                    let is_active = active_id == Some(entry.meta.id.as_str());
                    let border = if is_active {
                        Stroke::new(2.0_f32, palette.accent)
                    } else {
                        Stroke::new(1.0_f32, palette.border_subtle)
                    };

                    let frame_resp = egui::Frame::NONE
                        .fill(palette.bg_card)
                        .stroke(border)
                        .corner_radius(8.0)
                        .inner_margin(6.0)
                        .show(ui, |ui| {
                            ui.set_width(142.0);
                            ui.set_height(98.0);
                            ui.vertical_centered(|ui| {
                                // Subtle canvas well so light screenshots stay cleanly framed
                                egui::Frame::NONE
                                    .fill(palette.bg_canvas)
                                    .corner_radius(4.0)
                                    .show(ui, |ui| {
                                        ui.set_width(136.0);
                                        ui.set_height(70.0);
                                        ui.centered_and_justified(|ui| {
                                            if let Some(tex) = thumbs.get_or_load(
                                                ui.ctx(),
                                                library,
                                                &entry.meta.id,
                                            ) {
                                                let sz = fit_size(
                                                    tex.size_vec2(),
                                                    Vec2::new(132.0, 66.0),
                                                );
                                                ui.add(egui::Image::new(tex).fit_to_exact_size(sz));
                                            }
                                        });
                                    });

                                ui.add_space(4.0);
                                let time_str = entry.meta.created_at.format("%H:%M:%S").to_string();
                                let subtitle = format!(
                                    "{} • {}×{}",
                                    time_str, entry.meta.width, entry.meta.height
                                );
                                ui.label(
                                    RichText::new(subtitle)
                                        .size(11.5)
                                        .color(if is_active {
                                            palette.text_primary
                                        } else {
                                            palette.text_secondary
                                        }),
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
                            .button(RichText::new("Delete").color(palette.danger))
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

/// Full-page searchable and filterable Windows 11 Fluent Capture Library grid view.
pub fn show_library_grid(
    ui: &mut egui::Ui,
    library: &CaptureLibrary,
    thumbs: &mut ThumbnailCache,
    search_query: &mut String,
    mode_filter: &mut Option<CaptureMode>,
    active_id: Option<&str>,
    palette: &FluentPalette,
) -> Option<LibraryAction> {
    let mut action = None;

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Capture Library")
                .size(20.0)
                .strong()
                .color(palette.text_primary),
        );
        ui.add_space(16.0);
        ui.add(
            egui::TextEdit::singleline(search_query)
                .desired_width(250.0)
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
            if fluent_toolbar_button(ui, palette, Some(Icon::Folder), "Open Folder", true).clicked()
            {
                library.open_library_folder();
            }
        });
    });

    ui.add_space(4.0);
    ui.separator();
    ui.add_space(8.0);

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
                    .color(palette.text_secondary),
            );
        });
        return None;
    }

    let card_w = 258.0;
    let avail_w = ui.available_width().max(card_w);
    let cols = ((avail_w / (card_w + 14.0)).floor() as usize).max(1);

    egui::ScrollArea::vertical()
        .id_salt("library_grid_scroll")
        .show(ui, |ui| {
            egui::Grid::new("library_cards_grid")
                .spacing([14.0, 14.0])
                .show(ui, |ui| {
                    for (idx, entry) in filtered.iter().enumerate() {
                        let is_active = active_id == Some(entry.meta.id.as_str());
                        let stroke = if is_active {
                            Stroke::new(2.0_f32, palette.accent)
                        } else {
                            Stroke::new(1.0_f32, palette.border_subtle)
                        };

                        egui::Frame::NONE
                            .fill(palette.bg_card)
                            .stroke(stroke)
                            .corner_radius(8.0)
                            .inner_margin(10.0)
                            .show(ui, |ui| {
                                ui.set_width(card_w - 20.0);
                                ui.vertical(|ui| {
                                    let thumb_resp = egui::Frame::NONE
                                        .fill(palette.bg_canvas)
                                        .corner_radius(6.0)
                                        .show(ui, |ui| {
                                            ui.allocate_ui(Vec2::new(card_w - 20.0, 134.0), |ui| {
                                                ui.centered_and_justified(|ui| {
                                                    if let Some(tex) = thumbs.get_or_load(
                                                        ui.ctx(),
                                                        library,
                                                        &entry.meta.id,
                                                    ) {
                                                        let sz = fit_size(
                                                            tex.size_vec2(),
                                                            Vec2::new(card_w - 28.0, 126.0),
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
                                            .inner
                                        })
                                        .inner;

                                    if thumb_resp.clicked() {
                                        action = Some(LibraryAction::Open(entry.meta.id.clone()));
                                    }

                                    ui.add_space(8.0);
                                    let title = truncate_text(&entry.meta.source_title, 28);
                                    ui.label(
                                        RichText::new(title)
                                            .strong()
                                            .size(13.5)
                                            .color(palette.text_primary),
                                    );
                                    ui.label(
                                        RichText::new(format!(
                                            "{} • {}×{} • {}",
                                            entry.meta.mode.label(),
                                            entry.meta.width,
                                            entry.meta.height,
                                            entry.meta.created_at.format("%b %d, %H:%M")
                                        ))
                                        .size(11.5)
                                        .color(palette.text_secondary),
                                    );
                                    ui.add_space(6.0);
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
                                                RichText::new("Delete").color(palette.danger),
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
