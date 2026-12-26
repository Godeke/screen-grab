use crate::editor::{EditorDocument, EditorTool};
use crate::model::{Annotation, AnnotationKind, RgbaColor};
use crate::ui::theme::FluentPalette;
use egui::{Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2};

pub struct CanvasInteractionState {
    pub zoom: f32,
    pub pan: Vec2,
    pub fit_requested: bool,
    pub active_draw_start: Option<[f32; 2]>,
    pub active_draw_curr: Option<[f32; 2]>,
    pub active_freehand: Vec<[f32; 2]>,
    pub dragging_selected: bool,
    pub last_drag_img_pos: Option<[f32; 2]>,
    pub crop_rect: Option<([f32; 2], [f32; 2])>,
    pub editing_text_id: Option<u64>,
    pub text_edit_snapshot_taken: bool,
}

impl Default for CanvasInteractionState {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan: Vec2::ZERO,
            fit_requested: true,
            active_draw_start: None,
            active_draw_curr: None,
            active_freehand: Vec::new(),
            dragging_selected: false,
            last_drag_img_pos: None,
            crop_rect: None,
            editing_text_id: None,
            text_edit_snapshot_taken: false,
        }
    }
}

pub struct ToolStyle {
    pub color: RgbaColor,
    pub stroke_width: f32,
    pub filled: bool,
    pub rounding: f32,
    pub font_size: f32,
    pub text_bg_fill: bool,
    pub blur_block_size: u32,
}

impl Default for ToolStyle {
    fn default() -> Self {
        Self {
            color: RgbaColor::RED,
            stroke_width: 4.0,
            filled: false,
            rounding: 4.0,
            font_size: 22.0,
            text_bg_fill: true,
            blur_block_size: 12,
        }
    }
}

pub struct CanvasResult {
    pub annotations_changed: bool,
    pub crop_applied: bool,
}

/// Renders the interactive annotation editor canvas with GPU-accelerated live vector drawing,
/// zoom/pan, selection moving, inline text editing, live blur preview, and interactive crop.
#[allow(clippy::too_many_arguments)]
pub fn show_editor_canvas(
    ui: &mut egui::Ui,
    doc: &mut EditorDocument,
    texture: &egui::TextureHandle,
    tool: EditorTool,
    style: &ToolStyle,
    state: &mut CanvasInteractionState,
    palette: &FluentPalette,
) -> CanvasResult {
    let mut out = CanvasResult {
        annotations_changed: false,
        crop_applied: false,
    };

    let avail = ui.available_rect_before_wrap();
    let img_w = doc.base_image.width() as f32;
    let img_h = doc.base_image.height() as f32;

    if state.fit_requested && avail.width() > 40.0 && avail.height() > 40.0 {
        let pad = 36.0;
        let zx = (avail.width() - pad) / img_w.max(1.0);
        let zy = (avail.height() - pad) / img_h.max(1.0);
        state.zoom = zx.min(zy).clamp(0.08, 1.5);
        state.pan = Vec2::ZERO;
        state.fit_requested = false;
    }

    let (response, painter) = ui.allocate_painter(avail.size(), Sense::click_and_drag());
    let canvas_rect = response.rect;

    // Calm themed studio backdrop behind the captured screenshot
    painter.rect_filled(canvas_rect, 0.0, palette.bg_canvas);

    // Handle Ctrl+Scroll zoom & Scroll/Middle-drag pan
    if response.hovered() {
        let scroll_delta = ui.input(|i| i.smooth_scroll_delta);
        let zoom_delta = ui.input(|i| i.zoom_delta());
        if (zoom_delta - 1.0).abs() > 0.001 {
            let old_zoom = state.zoom;
            state.zoom = (state.zoom * zoom_delta).clamp(0.05, 8.0);
            if let Some(pointer) = response.hover_pos() {
                let center = canvas_rect.center() + state.pan;
                let rel = pointer - center;
                state.pan -= rel * (state.zoom / old_zoom - 1.0);
            }
        } else if scroll_delta != Vec2::ZERO {
            state.pan += scroll_delta;
        }
    }

    // Middle-mouse drag OR Space+drag pans canvas
    let space_held = ui.input(|i| i.key_down(egui::Key::Space));
    if response.dragged_by(egui::PointerButton::Middle)
        || (space_held && response.dragged_by(egui::PointerButton::Primary))
    {
        state.pan += response.drag_delta();
    }

    let disp_size = Vec2::new(img_w * state.zoom, img_h * state.zoom);
    let img_center = canvas_rect.center() + state.pan;
    let img_rect = Rect::from_center_size(img_center, disp_size);

    let zoom = state.zoom;
    let to_screen = |pt: [f32; 2]| -> Pos2 {
        Pos2::new(
            img_rect.left() + pt[0] * zoom,
            img_rect.top() + pt[1] * zoom,
        )
    };
    let to_image = |pos: Pos2| -> [f32; 2] {
        [
            (pos.x - img_rect.left()) / zoom,
            (pos.y - img_rect.top()) / zoom,
        ]
    };

    // Layered Fluent elevation shadow + crisp 1px border around captured image
    let shadow_alpha_outer = if palette.is_dark { 85 } else { 24 };
    let shadow_alpha_inner = if palette.is_dark { 130 } else { 38 };
    painter.rect_filled(
        img_rect.translate(Vec2::new(0.0, 4.0)).expand(5.0),
        6.0,
        Color32::from_rgba_unmultiplied(0, 0, 0, shadow_alpha_outer),
    );
    painter.rect_filled(
        img_rect.translate(Vec2::new(0.0, 2.0)).expand(2.0),
        3.0,
        Color32::from_rgba_unmultiplied(0, 0, 0, shadow_alpha_inner),
    );
    painter.image(
        texture.id(),
        img_rect,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );
    painter.rect_stroke(
        img_rect,
        0.0,
        Stroke::new(1.0_f32, palette.border_strong),
        StrokeKind::Outside,
    );

    // Paint all persisted annotations
    for ann in &doc.annotations {
        let is_selected = doc.selected_id == Some(ann.id);
        paint_annotation(
            &painter,
            ann,
            &to_screen,
            state.zoom,
            is_selected,
            palette.accent,
        );
    }

    // Paint in-progress drawing preview
    if let (Some(start), Some(curr)) = (state.active_draw_start, state.active_draw_curr) {
        let preview_kind = match tool {
            EditorTool::Arrow => Some(AnnotationKind::Arrow { start, end: curr }),
            EditorTool::Rect => Some(AnnotationKind::Rect {
                min: start,
                max: curr,
                filled: style.filled,
                rounding: style.rounding,
            }),
            EditorTool::Ellipse => Some(AnnotationKind::Ellipse {
                min: start,
                max: curr,
                filled: style.filled,
            }),
            EditorTool::Line => Some(AnnotationKind::Line { start, end: curr }),
            EditorTool::Highlight => Some(AnnotationKind::Highlight {
                min: start,
                max: curr,
            }),
            EditorTool::Blur => Some(AnnotationKind::Blur {
                min: start,
                max: curr,
                block_size: style.blur_block_size,
            }),
            EditorTool::Freehand => Some(AnnotationKind::Freehand {
                points: state.active_freehand.clone(),
            }),
            _ => None,
        };
        if let Some(kind) = preview_kind {
            let preview = Annotation {
                id: 0,
                color: style.color,
                stroke_width: style.stroke_width,
                kind,
            };
            paint_annotation(&painter, &preview, &to_screen, state.zoom, false, palette.accent);
        }
    }

    // Paint Crop overlay rectangle if Crop tool is active
    if tool == EditorTool::Crop {
        if let Some((c0, c1)) = state.crop_rect {
            let r = Rect::from_two_pos(to_screen(c0), to_screen(c1)).intersect(img_rect);
            if r.width() > 2.0 && r.height() > 2.0 {
                // Darken outside crop box
                let dim = Color32::from_rgba_unmultiplied(0, 0, 0, 145);
                painter.rect_filled(
                    Rect::from_min_max(img_rect.min, Pos2::new(img_rect.max.x, r.min.y)),
                    0.0,
                    dim,
                );
                painter.rect_filled(
                    Rect::from_min_max(Pos2::new(img_rect.min.x, r.max.y), img_rect.max),
                    0.0,
                    dim,
                );
                painter.rect_filled(
                    Rect::from_min_max(Pos2::new(img_rect.min.x, r.min.y), Pos2::new(r.min.x, r.max.y)),
                    0.0,
                    dim,
                );
                painter.rect_filled(
                    Rect::from_min_max(Pos2::new(r.max.x, r.min.y), Pos2::new(img_rect.max.x, r.max.y)),
                    0.0,
                    dim,
                );
                painter.rect_stroke(
                    r,
                    0.0,
                    Stroke::new(2.0_f32, palette.accent),
                    StrokeKind::Outside,
                );
            }
        }
    }

    // Pointer interaction (when not panning with Space)
    if !space_held {
        handle_canvas_pointer(
            &response,
            doc,
            tool,
            style,
            state,
            &to_image,
            &mut out,
        );
    }

    // Inline floating text editor when editing a Text annotation
    if let Some(edit_id) = state.editing_text_id {
        let pre_snapshot = if !state.text_edit_snapshot_taken {
            Some(doc.snapshot())
        } else {
            None
        };
        let mut text_edited = false;
        let mut close_editor = false;
        let mut found = false;

        if let Some(ann) = doc.annotations.iter_mut().find(|a| a.id == edit_id) {
            if let AnnotationKind::Text { pos, text, .. } = &mut ann.kind {
                found = true;
                let screen_pos = to_screen(*pos);
                egui::Area::new(egui::Id::new("inline_text_annotation_editor"))
                    .fixed_pos(screen_pos + Vec2::new(0.0, 28.0))
                    .order(egui::Order::Foreground)
                    .show(ui.ctx(), |ui| {
                        egui::Frame::popup(ui.style())
                            .fill(palette.bg_card)
                            .stroke(Stroke::new(1.5_f32, palette.accent))
                            .corner_radius(8.0)
                            .show(ui, |ui| {
                                ui.set_min_width(220.0);
                                let resp = ui.add(
                                    egui::TextEdit::multiline(text)
                                        .desired_rows(2)
                                        .hint_text("Type annotation text…"),
                                );
                                if resp.changed() {
                                    text_edited = true;
                                }
                                ui.horizontal(|ui| {
                                    if ui.button("Done").clicked()
                                        || ui.input(|i| i.key_pressed(egui::Key::Escape))
                                    {
                                        close_editor = true;
                                    }
                                });
                            });
                    });
            }
        }

        if text_edited {
            if let Some(snap) = pre_snapshot {
                doc.push_custom_undo_snapshot(snap);
                state.text_edit_snapshot_taken = true;
            }
            doc.dirty = true;
            out.annotations_changed = true;
        }
        if !found || close_editor {
            state.editing_text_id = None;
            state.text_edit_snapshot_taken = false;
        }
    }

    // Floating Apply/Cancel Crop pill when a crop box is drawn
    if tool == EditorTool::Crop {
        if let Some((c0, c1)) = state.crop_rect {
            let r = Rect::from_two_pos(to_screen(c0), to_screen(c1));
            egui::Area::new(egui::Id::new("crop_confirm_bar"))
                .fixed_pos(Pos2::new(
                    r.center().x - 90.0,
                    (r.max.y + 10.0).min(canvas_rect.max.y - 44.0),
                ))
                .order(egui::Order::Foreground)
                .show(ui.ctx(), |ui| {
                    egui::Frame::popup(ui.style())
                        .fill(palette.bg_card)
                        .stroke(Stroke::new(1.5_f32, palette.accent))
                        .corner_radius(8.0)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if ui.button("Apply Crop").clicked() {
                                    if doc.apply_crop(c0, c1) {
                                        state.crop_rect = None;
                                        state.fit_requested = true;
                                        out.crop_applied = true;
                                    }
                                }
                                if ui.button("Cancel").clicked() {
                                    state.crop_rect = None;
                                }
                            });
                        });
                });
        }
    }

    out
}

fn handle_canvas_pointer(
    response: &egui::Response,
    doc: &mut EditorDocument,
    tool: EditorTool,
    style: &ToolStyle,
    state: &mut CanvasInteractionState,
    to_image: &impl Fn(Pos2) -> [f32; 2],
    out: &mut CanvasResult,
) {
    // Single click actions
    if response.clicked_by(egui::PointerButton::Primary) {
        if let Some(pos) = response.interact_pointer_pos() {
            let img_pt = to_image(pos);
            match tool {
                EditorTool::Select => {
                    let hit = doc.hit_test(img_pt, 10.0 / state.zoom);
                    doc.selected_id = hit;
                    if let Some(id) = hit {
                        let is_text = doc
                            .annotations
                            .iter()
                            .any(|a| a.id == id && matches!(a.kind, AnnotationKind::Text { .. }));
                        state.editing_text_id = if is_text { Some(id) } else { None };
                        state.text_edit_snapshot_taken = false;
                    } else {
                        state.editing_text_id = None;
                        state.text_edit_snapshot_taken = false;
                    }
                }
                EditorTool::Text => {
                    let id = doc.add_annotation(
                        style.color,
                        style.stroke_width,
                        AnnotationKind::Text {
                            pos: img_pt,
                            text: "Label".to_string(),
                            font_size: style.font_size,
                            bg_fill: style.text_bg_fill,
                        },
                    );
                    state.editing_text_id = Some(id);
                    state.text_edit_snapshot_taken = false;
                    out.annotations_changed = true;
                }
                EditorTool::StepBadge => {
                    let num = doc.next_step_number;
                    doc.add_annotation(
                        style.color,
                        style.stroke_width,
                        AnnotationKind::StepBadge {
                            center: img_pt,
                            number: num,
                            radius: (style.font_size * 0.85).clamp(14.0, 32.0),
                        },
                    );
                    out.annotations_changed = true;
                }
                _ => {}
            }
        }
    }

    // Drag start
    if response.drag_started_by(egui::PointerButton::Primary) {
        if let Some(pos) = response.interact_pointer_pos() {
            let img_pt = to_image(pos);
            match tool {
                EditorTool::Select => {
                    if let Some(hit) = doc.hit_test(img_pt, 10.0 / state.zoom) {
                        doc.selected_id = Some(hit);
                        doc.push_undo_snapshot();
                        state.dragging_selected = true;
                        state.last_drag_img_pos = Some(img_pt);
                    } else {
                        doc.selected_id = None;
                        state.dragging_selected = false;
                    }
                }
                EditorTool::Crop => {
                    state.crop_rect = Some((img_pt, img_pt));
                }
                EditorTool::Freehand => {
                    state.active_draw_start = Some(img_pt);
                    state.active_draw_curr = Some(img_pt);
                    state.active_freehand = vec![img_pt];
                }
                EditorTool::Arrow
                | EditorTool::Rect
                | EditorTool::Ellipse
                | EditorTool::Line
                | EditorTool::Highlight
                | EditorTool::Blur => {
                    state.active_draw_start = Some(img_pt);
                    state.active_draw_curr = Some(img_pt);
                }
                _ => {}
            }
        }
    }

    // Drag update
    if response.dragged_by(egui::PointerButton::Primary) {
        if let Some(pos) = response.interact_pointer_pos() {
            let img_pt = to_image(pos);
            match tool {
                EditorTool::Select => {
                    if state.dragging_selected {
                        if let Some(prev) = state.last_drag_img_pos {
                            let dx = img_pt[0] - prev[0];
                            let dy = img_pt[1] - prev[1];
                            if let Some(sel) = doc.selected_mut() {
                                sel.translate(dx, dy);
                                doc.dirty = true;
                            }
                            state.last_drag_img_pos = Some(img_pt);
                        }
                    }
                }
                EditorTool::Crop => {
                    if let Some((start, _)) = state.crop_rect {
                        state.crop_rect = Some((start, img_pt));
                    }
                }
                EditorTool::Freehand => {
                    state.active_draw_curr = Some(img_pt);
                    if let Some(last) = state.active_freehand.last() {
                        let d2 = (img_pt[0] - last[0]).powi(2) + (img_pt[1] - last[1]).powi(2);
                        if d2 > 4.0 {
                            state.active_freehand.push(img_pt);
                        }
                    }
                }
                _ => {
                    if state.active_draw_start.is_some() {
                        state.active_draw_curr = Some(img_pt);
                    }
                }
            }
        }
    }

    // Drag finish
    if response.drag_stopped_by(egui::PointerButton::Primary) {
        if tool == EditorTool::Select {
            if state.dragging_selected {
                state.dragging_selected = false;
                state.last_drag_img_pos = None;
                out.annotations_changed = true;
            }
            return;
        }

        if let (Some(start), Some(end)) = (state.active_draw_start.take(), state.active_draw_curr.take()) {
            let dist = ((end[0] - start[0]).powi(2) + (end[1] - start[1]).powi(2)).sqrt();
            if dist >= 3.0 {
                let kind = match tool {
                    EditorTool::Arrow => Some(AnnotationKind::Arrow { start, end }),
                    EditorTool::Rect => Some(AnnotationKind::Rect {
                        min: [start[0].min(end[0]), start[1].min(end[1])],
                        max: [start[0].max(end[0]), start[1].max(end[1])],
                        filled: style.filled,
                        rounding: style.rounding,
                    }),
                    EditorTool::Ellipse => Some(AnnotationKind::Ellipse {
                        min: [start[0].min(end[0]), start[1].min(end[1])],
                        max: [start[0].max(end[0]), start[1].max(end[1])],
                        filled: style.filled,
                    }),
                    EditorTool::Line => Some(AnnotationKind::Line { start, end }),
                    EditorTool::Highlight => Some(AnnotationKind::Highlight {
                        min: [start[0].min(end[0]), start[1].min(end[1])],
                        max: [start[0].max(end[0]), start[1].max(end[1])],
                    }),
                    EditorTool::Blur => Some(AnnotationKind::Blur {
                        min: [start[0].min(end[0]), start[1].min(end[1])],
                        max: [start[0].max(end[0]), start[1].max(end[1])],
                        block_size: style.blur_block_size,
                    }),
                    EditorTool::Freehand => {
                        let pts = std::mem::take(&mut state.active_freehand);
                        if pts.len() >= 2 {
                            Some(AnnotationKind::Freehand { points: pts })
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                if let Some(k) = kind {
                    doc.add_annotation(style.color, style.stroke_width, k);
                    out.annotations_changed = true;
                }
            }
            state.active_freehand.clear();
        }
    }
}

fn paint_annotation(
    painter: &egui::Painter,
    ann: &Annotation,
    to_screen: &impl Fn([f32; 2]) -> Pos2,
    zoom: f32,
    selected: bool,
    accent: Color32,
) {
    let color = ann.color.to_egui();
    let sw = (ann.stroke_width * zoom).max(1.0);

    match &ann.kind {
        AnnotationKind::Highlight { min, max } => {
            let r = Rect::from_two_pos(to_screen(*min), to_screen(*max));
            let fill = Color32::from_rgba_unmultiplied(ann.color.r, ann.color.g, ann.color.b, 95);
            painter.rect_filled(r, 2.0, fill);
        }

        AnnotationKind::Rect {
            min,
            max,
            filled,
            rounding,
        } => {
            let r = Rect::from_two_pos(to_screen(*min), to_screen(*max));
            let cr = *rounding * zoom;
            if *filled {
                painter.rect_filled(r, cr, color);
            } else {
                painter.rect_stroke(r, cr, Stroke::new(sw, color), StrokeKind::Middle);
            }
        }

        AnnotationKind::Ellipse { min, max, filled } => {
            let r = Rect::from_two_pos(to_screen(*min), to_screen(*max));
            let center = r.center();
            let rx = r.width() * 0.5;
            let ry = r.height() * 0.5;
            let segs = 48;
            let pts: Vec<Pos2> = (0..segs)
                .map(|i| {
                    let a = (i as f32 / segs as f32) * std::f32::consts::TAU;
                    Pos2::new(center.x + rx * a.cos(), center.y + ry * a.sin())
                })
                .collect();
            if *filled {
                painter.add(Shape::convex_polygon(pts, color, Stroke::NONE));
            } else {
                painter.add(Shape::closed_line(pts, Stroke::new(sw, color)));
            }
        }

        AnnotationKind::Line { start, end } => {
            painter.line_segment([to_screen(*start), to_screen(*end)], Stroke::new(sw, color));
        }

        AnnotationKind::Arrow { start, end } => {
            let s = to_screen(*start);
            let e = to_screen(*end);
            let vec = e - s;
            let len = vec.length();
            if len < 2.0 {
                return;
            }
            let dir = vec / len;
            let perp = Vec2::new(-dir.y, dir.x);
            let head_len = (ann.stroke_width * 4.2 * zoom)
                .clamp(10.0, 44.0)
                .min(len * 0.45);
            let head_hw = head_len * 0.55;
            let shaft_end = e - dir * (head_len * 0.72);

            painter.line_segment([s, shaft_end], Stroke::new(sw, color));
            let tri = vec![
                e,
                e - dir * head_len + perp * head_hw,
                e - dir * head_len - perp * head_hw,
            ];
            painter.add(Shape::convex_polygon(tri, color, Stroke::NONE));
        }

        AnnotationKind::Freehand { points } => {
            if points.len() >= 2 {
                let pts: Vec<Pos2> = points.iter().map(|p| to_screen(*p)).collect();
                painter.add(Shape::line(pts, Stroke::new(sw, color)));
            }
        }

        AnnotationKind::Text {
            pos,
            text,
            font_size,
            bg_fill,
        } => {
            let p = to_screen(*pos);
            let fs = (*font_size * zoom).clamp(8.0, 140.0);
            let galley = painter.layout_no_wrap(text.clone(), FontId::proportional(fs), color);
            let pad = Vec2::new(8.0 * zoom, 6.0 * zoom);
            let box_rect = Rect::from_min_size(p, galley.size() + pad * 2.0);
            if *bg_fill {
                let luma = (ann.color.r as u32 * 77
                    + ann.color.g as u32 * 150
                    + ann.color.b as u32 * 29)
                    >> 8;
                let bg = if luma > 160 {
                    Color32::from_rgba_unmultiplied(17, 24, 39, 225)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 235)
                };
                painter.rect_filled(box_rect, 6.0 * zoom, bg);
                painter.rect_stroke(
                    box_rect,
                    6.0 * zoom,
                    Stroke::new((1.5 * zoom).max(1.0), color),
                    StrokeKind::Middle,
                );
            }
            painter.galley(p + pad, galley, color);
        }

        AnnotationKind::StepBadge {
            center,
            number,
            radius,
        } => {
            let c = to_screen(*center);
            let r = *radius * zoom;
            painter.circle_filled(c, r, color);
            painter.circle_stroke(c, r, Stroke::new((2.0 * zoom).max(1.0), Color32::WHITE));
            painter.text(
                c,
                egui::Align2::CENTER_CENTER,
                number.to_string(),
                FontId::proportional((r * 1.15).max(8.0)),
                Color32::WHITE,
            );
        }

        AnnotationKind::Blur {
            min,
            max,
            block_size,
        } => {
            // Live stylized mosaic preview on canvas (real pixelate is applied on export/copy/thumb)
            let r = Rect::from_two_pos(to_screen(*min), to_screen(*max));
            let cell = (*block_size as f32 * zoom).max(6.0);
            let cols = (r.width() / cell).ceil().clamp(1.0, 60.0) as i32;
            let rows = (r.height() / cell).ceil().clamp(1.0, 60.0) as i32;
            for ry in 0..rows {
                for rx in 0..cols {
                    let shade = if (rx + ry) % 2 == 0 { 42 } else { 62 };
                    let cr = Rect::from_min_max(
                        Pos2::new(r.left() + rx as f32 * cell, r.top() + ry as f32 * cell),
                        Pos2::new(
                            (r.left() + (rx + 1) as f32 * cell).min(r.right()),
                            (r.top() + (ry + 1) as f32 * cell).min(r.bottom()),
                        ),
                    );
                    painter.rect_filled(
                        cr,
                        0.0,
                        Color32::from_rgba_unmultiplied(shade, shade + 4, shade + 10, 215),
                    );
                }
            }
            painter.rect_stroke(
                r,
                0.0,
                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 110)),
                StrokeKind::Inside,
            );
        }
    }

    if selected {
        let (min, max) = ann.bounding_box();
        let sel_rect = Rect::from_two_pos(to_screen(min), to_screen(max)).expand(5.0);
        painter.rect_stroke(
            sel_rect,
            2.0,
            Stroke::new(1.5_f32, accent),
            StrokeKind::Outside,
        );
    }
}
