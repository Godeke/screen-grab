use crate::editor::EditorTool;
use crate::ui::theme::FluentPalette;
use egui::{Color32, FontId, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

/// Crisp procedural vector icons painted directly on the GPU so we never hit missing Unicode
/// glyph squares (`□`) on any Windows system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Capture,
    Select,
    Arrow,
    Box,
    Oval,
    Line,
    Highlight,
    Pen,
    Text,
    Step,
    Blur,
    Crop,
    Undo,
    Redo,
    Copy,
    Save,
    Folder,
    ChevronDown,
    ChevronUp,
    Trash,
    ZoomIn,
    ZoomOut,
    Fit,
}

impl Icon {
    pub fn for_tool(tool: EditorTool) -> Self {
        match tool {
            EditorTool::Select => Icon::Select,
            EditorTool::Arrow => Icon::Arrow,
            EditorTool::Rect => Icon::Box,
            EditorTool::Ellipse => Icon::Oval,
            EditorTool::Line => Icon::Line,
            EditorTool::Highlight => Icon::Highlight,
            EditorTool::Freehand => Icon::Pen,
            EditorTool::Text => Icon::Text,
            EditorTool::StepBadge => Icon::Step,
            EditorTool::Blur => Icon::Blur,
            EditorTool::Crop => Icon::Crop,
        }
    }
}

/// Paints a crisp 16×16-style vector icon centered inside `rect`.
pub fn paint_icon(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height()) * 0.42;
    let stroke = Stroke::new(1.6_f32, color);
    let thin = Stroke::new(1.3_f32, color);

    match icon {
        Icon::Capture => {
            // Viewfinder brackets + center dot
            let arm = s * 0.52;
            let corners = [
                [pos2(c.x - s, c.y - s + arm), pos2(c.x - s, c.y - s), pos2(c.x - s + arm, c.y - s)],
                [pos2(c.x + s - arm, c.y - s), pos2(c.x + s, c.y - s), pos2(c.x + s, c.y - s + arm)],
                [pos2(c.x + s, c.y + s - arm), pos2(c.x + s, c.y + s), pos2(c.x + s - arm, c.y + s)],
                [pos2(c.x - s + arm, c.y + s), pos2(c.x - s, c.y + s), pos2(c.x - s, c.y + s - arm)],
            ];
            for pts in corners {
                painter.add(Shape::line(pts.to_vec(), stroke));
            }
            painter.circle_filled(c, s * 0.30, color);
        }

        Icon::Select => {
            // Classic pointer arrow
            let pts = vec![
                pos2(c.x - s * 0.55, c.y - s * 0.85),
                pos2(c.x - s * 0.55, c.y + s * 0.72),
                pos2(c.x - s * 0.12, c.y + s * 0.32),
                pos2(c.x + s * 0.25, c.y + s * 0.90),
                pos2(c.x + s * 0.48, c.y + s * 0.76),
                pos2(c.x + s * 0.12, c.y + s * 0.18),
                pos2(c.x + s * 0.68, c.y + s * 0.14),
            ];
            painter.add(Shape::closed_line(pts, thin));
        }

        Icon::Arrow => {
            let p0 = pos2(c.x - s * 0.85, c.y + s * 0.80);
            let p1 = pos2(c.x + s * 0.80, c.y - s * 0.80);
            painter.line_segment([p0, p1], stroke);
            painter.line_segment([p1, pos2(p1.x - s * 0.75, p1.y)], stroke);
            painter.line_segment([p1, pos2(p1.x, p1.y + s * 0.75)], stroke);
        }

        Icon::Box => {
            let r = Rect::from_center_size(c, vec2(s * 1.75, s * 1.35));
            painter.rect_stroke(r, 2.5, stroke, StrokeKind::Middle);
        }

        Icon::Oval => {
            let rx = s * 0.92;
            let ry = s * 0.68;
            let pts: Vec<Pos2> = (0..24)
                .map(|i| {
                    let a = (i as f32 / 24.0) * std::f32::consts::TAU;
                    pos2(c.x + rx * a.cos(), c.y + ry * a.sin())
                })
                .collect();
            painter.add(Shape::closed_line(pts, stroke));
        }

        Icon::Line => {
            let p0 = pos2(c.x - s * 0.85, c.y + s * 0.75);
            let p1 = pos2(c.x + s * 0.85, c.y - s * 0.75);
            painter.line_segment([p0, p1], stroke);
            painter.circle_filled(p0, 2.0, color);
            painter.circle_filled(p1, 2.0, color);
        }

        Icon::Highlight => {
            // Marker bar + angled nib
            let bar = Rect::from_min_max(
                pos2(c.x - s * 0.85, c.y + s * 0.42),
                pos2(c.x + s * 0.85, c.y + s * 0.85),
            );
            painter.rect_filled(bar, 1.5, color.gamma_multiply(0.55));
            let nib = vec![
                pos2(c.x - s * 0.45, c.y + s * 0.30),
                pos2(c.x + s * 0.30, c.y - s * 0.82),
                pos2(c.x + s * 0.78, c.y - s * 0.45),
                pos2(c.x + s * 0.02, c.y + s * 0.30),
            ];
            painter.add(Shape::closed_line(nib, thin));
        }

        Icon::Pen => {
            // Smooth freehand stroke
            let pts = vec![
                pos2(c.x - s * 0.85, c.y + s * 0.55),
                pos2(c.x - s * 0.30, c.y - s * 0.55),
                pos2(c.x + s * 0.25, c.y + s * 0.45),
                pos2(c.x + s * 0.85, c.y - s * 0.55),
            ];
            painter.add(Shape::line(pts, stroke));
        }

        Icon::Text => {
            let top_y = c.y - s * 0.72;
            let bot_y = c.y + s * 0.78;
            painter.line_segment([pos2(c.x - s * 0.75, top_y), pos2(c.x + s * 0.75, top_y)], stroke);
            painter.line_segment([pos2(c.x, top_y), pos2(c.x, bot_y)], stroke);
            painter.line_segment([pos2(c.x - s * 0.32, bot_y), pos2(c.x + s * 0.32, bot_y)], thin);
        }

        Icon::Step => {
            painter.circle_stroke(c, s * 0.88, stroke);
            painter.text(
                c,
                egui::Align2::CENTER_CENTER,
                "1",
                FontId::proportional((s * 1.35).max(9.0)),
                color,
            );
        }

        Icon::Blur => {
            // Crisp 3x3 mosaic grid
            let step = s * 0.62;
            let sq = step * 0.74;
            for ry in -1i32..=1 {
                for rx in -1i32..=1 {
                    let center = pos2(c.x + rx as f32 * step, c.y + ry as f32 * step);
                    let alpha = if (rx + ry).abs() % 2 == 0 { 1.0 } else { 0.42 };
                    painter.rect_filled(
                        Rect::from_center_size(center, Vec2::splat(sq)),
                        1.0,
                        color.gamma_multiply(alpha),
                    );
                }
            }
        }

        Icon::Crop => {
            let off = s * 0.48;
            let ext = s * 0.90;
            // Vertical & horizontal intersecting crop bars
            painter.line_segment([pos2(c.x - off, c.y - ext), pos2(c.x - off, c.y + off)], stroke);
            painter.line_segment([pos2(c.x - off, c.y + off), pos2(c.x + ext, c.y + off)], stroke);
            painter.line_segment([pos2(c.x - ext, c.y - off), pos2(c.x + off, c.y - off)], stroke);
            painter.line_segment([pos2(c.x + off, c.y - off), pos2(c.x + off, c.y + ext)], stroke);
        }

        Icon::Undo => {
            let y_top = c.y - s * 0.28;
            let y_bot = c.y + s * 0.56;
            let r = (y_bot - y_top) * 0.5;
            let left = c.x - s * 0.72;
            let arc_cx = c.x + s * 0.28;
            let arc_cy = (y_top + y_bot) * 0.5;

            let mut pts = vec![pos2(left, y_top), pos2(arc_cx, y_top)];
            for i in 1..=6 {
                let a = -std::f32::consts::FRAC_PI_2
                    + (i as f32 / 6.0) * std::f32::consts::PI;
                pts.push(pos2(arc_cx + r * a.cos(), arc_cy + r * a.sin()));
            }
            pts.push(pos2(c.x - s * 0.25, y_bot));
            painter.add(Shape::line(pts, stroke));

            painter.line_segment(
                [pos2(left, y_top), pos2(left + s * 0.44, y_top - s * 0.40)],
                stroke,
            );
            painter.line_segment(
                [pos2(left, y_top), pos2(left + s * 0.44, y_top + s * 0.40)],
                stroke,
            );
        }

        Icon::Redo => {
            let y_top = c.y - s * 0.28;
            let y_bot = c.y + s * 0.56;
            let r = (y_bot - y_top) * 0.5;
            let right = c.x + s * 0.72;
            let arc_cx = c.x - s * 0.28;
            let arc_cy = (y_top + y_bot) * 0.5;

            let mut pts = vec![pos2(right, y_top), pos2(arc_cx, y_top)];
            for i in 1..=6 {
                let a = -std::f32::consts::FRAC_PI_2
                    - (i as f32 / 6.0) * std::f32::consts::PI;
                pts.push(pos2(arc_cx + r * a.cos(), arc_cy + r * a.sin()));
            }
            pts.push(pos2(c.x + s * 0.25, y_bot));
            painter.add(Shape::line(pts, stroke));

            painter.line_segment(
                [pos2(right, y_top), pos2(right - s * 0.44, y_top - s * 0.40)],
                stroke,
            );
            painter.line_segment(
                [pos2(right, y_top), pos2(right - s * 0.44, y_top + s * 0.40)],
                stroke,
            );
        }

        Icon::Copy => {
            let front = Rect::from_min_max(
                pos2(c.x - s * 0.25, c.y - s * 0.28),
                pos2(c.x + s * 0.80, c.y + s * 0.85),
            );
            painter.rect_stroke(front, 2.0, thin, StrokeKind::Middle);
            painter.add(Shape::line(
                vec![
                    pos2(c.x - s * 0.32, c.y + s * 0.40),
                    pos2(c.x - s * 0.78, c.y + s * 0.40),
                    pos2(c.x - s * 0.78, c.y - s * 0.82),
                    pos2(c.x + s * 0.30, c.y - s * 0.82),
                    pos2(c.x + s * 0.30, c.y - s * 0.34),
                ],
                thin,
            ));
        }

        Icon::Save => {
            // Download tray + downward arrow
            let y_tray = c.y + s * 0.72;
            painter.add(Shape::line(
                vec![
                    pos2(c.x - s * 0.82, c.y + s * 0.25),
                    pos2(c.x - s * 0.82, y_tray),
                    pos2(c.x + s * 0.82, y_tray),
                    pos2(c.x + s * 0.82, c.y + s * 0.25),
                ],
                stroke,
            ));
            let tip = pos2(c.x, c.y + s * 0.35);
            painter.line_segment([pos2(c.x, c.y - s * 0.82), tip], stroke);
            painter.line_segment([tip, pos2(c.x - s * 0.45, tip.y - s * 0.42)], stroke);
            painter.line_segment([tip, pos2(c.x + s * 0.45, tip.y - s * 0.42)], stroke);
        }

        Icon::Folder => {
            let pts = vec![
                pos2(c.x - s * 0.85, c.y - s * 0.65),
                pos2(c.x - s * 0.20, c.y - s * 0.65),
                pos2(c.x + s * 0.02, c.y - s * 0.35),
                pos2(c.x + s * 0.85, c.y - s * 0.35),
                pos2(c.x + s * 0.85, c.y + s * 0.68),
                pos2(c.x - s * 0.85, c.y + s * 0.68),
            ];
            painter.add(Shape::closed_line(pts, thin));
        }

        Icon::ChevronDown => {
            painter.add(Shape::line(
                vec![
                    pos2(c.x - s * 0.68, c.y - s * 0.25),
                    pos2(c.x, c.y + s * 0.42),
                    pos2(c.x + s * 0.68, c.y - s * 0.25),
                ],
                stroke,
            ));
        }

        Icon::ChevronUp => {
            painter.add(Shape::line(
                vec![
                    pos2(c.x - s * 0.68, c.y + s * 0.25),
                    pos2(c.x, c.y - s * 0.42),
                    pos2(c.x + s * 0.68, c.y + s * 0.25),
                ],
                stroke,
            ));
        }

        Icon::Trash => {
            painter.line_segment([pos2(c.x - s * 0.78, c.y - s * 0.45), pos2(c.x + s * 0.78, c.y - s * 0.45)], thin);
            painter.line_segment([pos2(c.x - s * 0.32, c.y - s * 0.78), pos2(c.x + s * 0.32, c.y - s * 0.78)], thin);
            let body = Rect::from_min_max(
                pos2(c.x - s * 0.56, c.y - s * 0.42),
                pos2(c.x + s * 0.56, c.y + s * 0.80),
            );
            painter.rect_stroke(body, 1.5, thin, StrokeKind::Middle);
        }

        Icon::ZoomIn => {
            painter.line_segment([pos2(c.x - s * 0.65, c.y), pos2(c.x + s * 0.65, c.y)], stroke);
            painter.line_segment([pos2(c.x, c.y - s * 0.65), pos2(c.x, c.y + s * 0.65)], stroke);
        }

        Icon::ZoomOut => {
            painter.line_segment([pos2(c.x - s * 0.65, c.y), pos2(c.x + s * 0.65, c.y)], stroke);
        }

        Icon::Fit => {
            let arm = s * 0.52;
            let corners = [
                [pos2(c.x - s, c.y - s + arm), pos2(c.x - s, c.y - s), pos2(c.x - s + arm, c.y - s)],
                [pos2(c.x + s - arm, c.y - s), pos2(c.x + s, c.y - s), pos2(c.x + s, c.y - s + arm)],
                [pos2(c.x + s, c.y + s - arm), pos2(c.x + s, c.y + s), pos2(c.x + s - arm, c.y + s)],
                [pos2(c.x - s + arm, c.y + s), pos2(c.x - s, c.y + s), pos2(c.x - s, c.y + s - arm)],
            ];
            for pts in corners {
                painter.add(Shape::line(pts.to_vec(), thin));
            }
        }
    }
}

/// Windows 11 Fluent left-rail navigation/tool item with signature left-edge accent indicator pill,
/// crisp vector icon, and legible label.
pub fn fluent_tool_rail_item(
    ui: &mut Ui,
    palette: &FluentPalette,
    icon: Icon,
    label: &str,
    tooltip: &str,
    selected: bool,
) -> Response {
    let desired = vec2(ui.available_width().max(94.0), 34.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let fill = if selected {
            palette.bg_card
        } else if resp.hovered() {
            palette.bg_hover
        } else {
            Color32::TRANSPARENT
        };

        if fill != Color32::TRANSPARENT {
            ui.painter().rect_filled(rect, 6.0, fill);
        }
        if selected {
            ui.painter().rect_stroke(
                rect,
                6.0,
                Stroke::new(1.0_f32, palette.border_subtle),
                StrokeKind::Inside,
            );
            // Windows 11 signature vertical rounded accent indicator pill on the left edge
            let pill = Rect::from_min_max(
                pos2(rect.left() + 3.0, rect.top() + 8.0),
                pos2(rect.left() + 6.5, rect.bottom() - 8.0),
            );
            ui.painter().rect_filled(pill, 2.0, palette.accent);
        }

        let icon_rect = Rect::from_center_size(pos2(rect.left() + 21.0, rect.center().y), vec2(16.0, 16.0));
        let icon_color = if selected {
            palette.accent
        } else {
            palette.text_secondary
        };
        paint_icon(ui.painter(), icon_rect, icon, icon_color);

        let text_color = if selected {
            palette.text_primary
        } else {
            palette.text_primary.gamma_multiply(0.92)
        };
        ui.painter().text(
            pos2(rect.left() + 36.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            FontId::proportional(13.0),
            text_color,
        );
    }

    resp.on_hover_text(tooltip)
}

/// Windows 11 Fluent primary / filled button (with optional crisp vector icon).
pub fn fluent_filled_button(
    ui: &mut Ui,
    icon: Option<Icon>,
    label: &str,
    fill: Color32,
    hover_fill: Color32,
    text_color: Color32,
    enabled: bool,
) -> Response {
    let font = FontId::proportional(13.0);
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, text_color);
    let icon_w = if icon.is_some() { 20.0 } else { 0.0 };
    let desired = vec2(galley.size().x + icon_w + 22.0, 32.0);

    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(desired, sense);

    if ui.is_rect_visible(rect) {
        let bg = if !enabled {
            fill.gamma_multiply(0.45)
        } else if resp.is_pointer_button_down_on() {
            hover_fill.gamma_multiply(0.92)
        } else if resp.hovered() {
            hover_fill
        } else {
            fill
        };
        let fg = if enabled {
            text_color
        } else {
            text_color.gamma_multiply(0.65)
        };

        ui.painter().rect_filled(rect, 6.0, bg);

        let mut x = rect.left() + 11.0;
        if let Some(ic) = icon {
            let ir = Rect::from_center_size(pos2(x + 7.0, rect.center().y), vec2(15.0, 15.0));
            paint_icon(ui.painter(), ir, ic, fg);
            x += 20.0;
        }
        ui.painter().galley(
            pos2(x, rect.center().y - galley.size().y * 0.5),
            galley,
            fg,
        );
    }
    resp
}

/// Windows 11 Fluent subtle/secondary toolbar button with icon and optional text.
pub fn fluent_toolbar_button(
    ui: &mut Ui,
    palette: &FluentPalette,
    icon: Option<Icon>,
    label: &str,
    enabled: bool,
) -> Response {
    let fg = if enabled {
        palette.text_primary
    } else {
        palette.text_secondary.gamma_multiply(0.55)
    };
    let font = FontId::proportional(13.0);
    let galley = if label.is_empty() {
        None
    } else {
        Some(ui.painter().layout_no_wrap(label.to_owned(), font, fg))
    };
    let text_w = galley.as_ref().map_or(0.0, |g| g.size().x);
    let icon_w = match (icon.is_some(), !label.is_empty()) {
        (true, true) => 20.0,
        (true, false) => 16.0,
        (false, _) => 0.0,
    };
    let h_pad = if label.is_empty() { 14.0 } else { 18.0 };
    let desired = vec2((text_w + icon_w + h_pad).max(30.0), 30.0);

    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(desired, sense);

    if ui.is_rect_visible(rect) {
        let (bg, border) = if !enabled {
            (Color32::TRANSPARENT, Color32::TRANSPARENT)
        } else if resp.is_pointer_button_down_on() {
            (palette.bg_active, palette.border_strong)
        } else if resp.hovered() {
            (palette.bg_hover, palette.border_subtle)
        } else {
            (Color32::TRANSPARENT, Color32::TRANSPARENT)
        };

        if bg != Color32::TRANSPARENT {
            ui.painter().rect_filled(rect, 6.0, bg);
        }
        if border != Color32::TRANSPARENT {
            ui.painter()
                .rect_stroke(rect, 6.0, Stroke::new(1.0_f32, border), StrokeKind::Inside);
        }

        let content_w = icon_w + text_w;
        let mut x = rect.center().x - content_w * 0.5;
        if let Some(ic) = icon {
            let ir = Rect::from_center_size(pos2(x + 8.0, rect.center().y), vec2(15.0, 15.0));
            paint_icon(ui.painter(), ir, ic, fg);
            x += icon_w;
        }
        if let Some(g) = galley {
            ui.painter()
                .galley(pos2(x, rect.center().y - g.size().y * 0.5), g, fg);
        }
    }
    resp
}

/// Windows 11 Fluent top pivot tab with subtle elevated pill & bottom accent underline.
pub fn fluent_pivot_tab(
    ui: &mut Ui,
    palette: &FluentPalette,
    label: &str,
    selected: bool,
) -> Response {
    let fg = if selected {
        palette.text_primary
    } else {
        palette.text_secondary
    };
    let font = FontId::proportional(13.5);
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, fg);
    let desired = vec2(galley.size().x + 22.0, 32.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        if selected {
            ui.painter().rect_filled(rect, 6.0, palette.bg_card);
            ui.painter().rect_stroke(
                rect,
                6.0,
                Stroke::new(1.0_f32, palette.border_subtle),
                StrokeKind::Inside,
            );
            // Subtle Windows 11 bottom accent indicator pill
            let underline = Rect::from_min_max(
                pos2(rect.center().x - 10.0, rect.bottom() - 3.0),
                pos2(rect.center().x + 10.0, rect.bottom() - 0.5),
            );
            ui.painter().rect_filled(underline, 1.5, palette.accent);
        } else if resp.hovered() {
            ui.painter().rect_filled(rect, 6.0, palette.bg_hover);
        }

        ui.painter().galley(
            pos2(
                rect.center().x - galley.size().x * 0.5,
                rect.center().y - galley.size().y * 0.5,
            ),
            galley,
            fg,
        );
    }
    resp
}
