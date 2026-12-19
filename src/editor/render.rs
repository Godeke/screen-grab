use crate::model::{Annotation, AnnotationKind, RgbaColor};
use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use image::RgbaImage;
use std::sync::OnceLock;
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform,
};

static SYSTEM_FONT: OnceLock<Option<FontArc>> = OnceLock::new();
static SYSTEM_FONT_BOLD: OnceLock<Option<FontArc>> = OnceLock::new();

fn load_system_font(bold: bool) -> Option<&'static FontArc> {
    let cell = if bold {
        &SYSTEM_FONT_BOLD
    } else {
        &SYSTEM_FONT
    };
    cell.get_or_init(|| {
        let candidates = if bold {
            [
                r"C:\Windows\Fonts\segoeuib.ttf",
                r"C:\Windows\Fonts\arialbd.ttf",
                r"C:\Windows\Fonts\segoeui.ttf",
            ]
        } else {
            [
                r"C:\Windows\Fonts\segoeui.ttf",
                r"C:\Windows\Fonts\arial.ttf",
                r"C:\Windows\Fonts\calibri.ttf",
            ]
        };
        for path in candidates {
            if let Ok(bytes) = std::fs::read(path) {
                if let Ok(font) = FontArc::try_from_vec(bytes) {
                    return Some(font);
                }
            }
        }
        None
    })
    .as_ref()
}

/// Renders all vector annotations, highlights, blurs, step badges, and text labels cleanly onto a
/// copy of `base` using anti-aliased `tiny-skia` paths and `ab_glyph` typography.
pub fn render_annotated(base: &RgbaImage, annotations: &[Annotation]) -> RgbaImage {
    let mut working = base.clone();
    if annotations.is_empty() {
        return working;
    }

    // Pass 1: Pixelate / Blur redaction annotations directly onto image pixels
    for ann in annotations {
        if let AnnotationKind::Blur {
            min,
            max,
            block_size,
        } = ann.kind
        {
            apply_pixelate(&mut working, min, max, block_size.max(4));
        }
    }

    let w = working.width();
    let h = working.height();
    let Some(mut pixmap) = Pixmap::new(w, h) else {
        return working;
    };

    // Copy straight RGBA -> premultiplied RGBA for tiny-skia
    {
        let src = working.as_raw();
        let dst = pixmap.data_mut();
        for (s, d) in src.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
            let a = s[3] as u16;
            d[0] = ((s[0] as u16 * a) / 255) as u8;
            d[1] = ((s[1] as u16 * a) / 255) as u8;
            d[2] = ((s[2] as u16 * a) / 255) as u8;
            d[3] = s[3];
        }
    }

    // Pass 2: Vector shapes via tiny-skia
    for ann in annotations {
        draw_annotation_vector(&mut pixmap, ann);
    }

    // Un-premultiply back into `working`
    {
        let src = pixmap.data();
        let dst = working.as_mut();
        for (s, d) in src.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
            let a = s[3];
            if a == 255 {
                d.copy_from_slice(s);
            } else if a == 0 {
                d.copy_from_slice(&[0, 0, 0, 0]);
            } else {
                let af = a as f32 / 255.0;
                d[0] = ((s[0] as f32 / af).min(255.0)) as u8;
                d[1] = ((s[1] as f32 / af).min(255.0)) as u8;
                d[2] = ((s[2] as f32 / af).min(255.0)) as u8;
                d[3] = a;
            }
        }
    }

    // Pass 3: Crisp anti-aliased text & step badge numbers via ab_glyph
    for ann in annotations {
        match &ann.kind {
            AnnotationKind::Text {
                pos,
                text,
                font_size,
                ..
            } => {
                if let Some(font) = load_system_font(false) {
                    draw_multiline_text(
                        &mut working,
                        font,
                        text,
                        pos[0] + 8.0,
                        pos[1] + 6.0,
                        *font_size,
                        ann.color,
                    );
                }
            }
            AnnotationKind::StepBadge {
                center,
                number,
                radius,
            } => {
                if let Some(font) = load_system_font(true) {
                    let label = number.to_string();
                    let font_size = (*radius * 1.25).max(12.0);
                    let (tw, th) = measure_text(font, &label, font_size);
                    draw_multiline_text(
                        &mut working,
                        font,
                        &label,
                        center[0] - tw * 0.5,
                        center[1] - th * 0.52,
                        font_size,
                        RgbaColor::WHITE,
                    );
                }
            }
            _ => {}
        }
    }

    working
}

fn to_skia_color(c: RgbaColor) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, c.a)
}

fn draw_annotation_vector(pixmap: &mut Pixmap, ann: &Annotation) {
    let mut paint = Paint {
        anti_alias: true,
        ..Default::default()
    };
    paint.set_color(to_skia_color(ann.color));

    let stroke = Stroke {
        width: ann.stroke_width.max(1.0),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    };

    match &ann.kind {
        AnnotationKind::Highlight { min, max } => {
            let x0 = min[0].min(max[0]);
            let y0 = min[1].min(max[1]);
            let w = (max[0] - min[0]).abs();
            let h = (max[1] - min[1]).abs();
            if let Some(rect) = Rect::from_xywh(x0, y0, w, h) {
                let mut p = Paint {
                    anti_alias: true,
                    ..Default::default()
                };
                p.set_color(Color::from_rgba8(ann.color.r, ann.color.g, ann.color.b, 95));
                pixmap.fill_rect(rect, &p, Transform::identity(), None);
            }
        }

        AnnotationKind::Rect {
            min,
            max,
            filled,
            rounding,
        } => {
            let x0 = min[0].min(max[0]);
            let y0 = min[1].min(max[1]);
            let x1 = min[0].max(max[0]);
            let y1 = min[1].max(max[1]);
            if let Some(path) = build_rounded_rect_path(x0, y0, x1 - x0, y1 - y0, *rounding) {
                if *filled {
                    pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
                } else {
                    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                }
            }
        }

        AnnotationKind::Ellipse { min, max, filled } => {
            let x0 = min[0].min(max[0]);
            let y0 = min[1].min(max[1]);
            let w = (max[0] - min[0]).abs();
            let h = (max[1] - min[1]).abs();
            if let Some(rect) = Rect::from_xywh(x0, y0, w, h) {
                if let Some(path) = PathBuilder::from_oval(rect) {
                    if *filled {
                        pixmap.fill_path(
                            &path,
                            &paint,
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        );
                    } else {
                        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                    }
                }
            }
        }

        AnnotationKind::Line { start, end } => {
            let mut pb = PathBuilder::new();
            pb.move_to(start[0], start[1]);
            pb.line_to(end[0], end[1]);
            if let Some(path) = pb.finish() {
                pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
            }
        }

        AnnotationKind::Arrow { start, end } => {
            let dx = end[0] - start[0];
            let dy = end[1] - start[1];
            let len = (dx * dx + dy * dy).sqrt();
            if len < 2.0 {
                return;
            }
            let ux = dx / len;
            let uy = dy / len;
            let px = -uy;
            let py = ux;

            let head_len = (ann.stroke_width * 4.2).clamp(12.0, 34.0).min(len * 0.45);
            let head_half_w = head_len * 0.55;
            let shaft_end_x = end[0] - ux * (head_len * 0.72);
            let shaft_end_y = end[1] - uy * (head_len * 0.72);

            let mut pb = PathBuilder::new();
            pb.move_to(start[0], start[1]);
            pb.line_to(shaft_end_x, shaft_end_y);
            if let Some(shaft) = pb.finish() {
                pixmap.stroke_path(&shaft, &paint, &stroke, Transform::identity(), None);
            }

            let mut hb = PathBuilder::new();
            hb.move_to(end[0], end[1]);
            hb.line_to(
                end[0] - ux * head_len + px * head_half_w,
                end[1] - uy * head_len + py * head_half_w,
            );
            hb.line_to(
                end[0] - ux * head_len - px * head_half_w,
                end[1] - uy * head_len - py * head_half_w,
            );
            hb.close();
            if let Some(head) = hb.finish() {
                pixmap.fill_path(&head, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }

        AnnotationKind::Freehand { points } => {
            if points.len() >= 2 {
                let mut pb = PathBuilder::new();
                pb.move_to(points[0][0], points[0][1]);
                for pt in &points[1..] {
                    pb.line_to(pt[0], pt[1]);
                }
                if let Some(path) = pb.finish() {
                    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                }
            }
        }

        AnnotationKind::Text {
            pos,
            text,
            font_size,
            bg_fill,
        } => {
            if *bg_fill {
                let (tw, th) = if let Some(font) = load_system_font(false) {
                    measure_multiline_text(font, text, *font_size)
                } else {
                    let (_, max) = ann.bounding_box();
                    (max[0] - pos[0] - 16.0, max[1] - pos[1] - 12.0)
                };
                if let Some(path) =
                    build_rounded_rect_path(pos[0], pos[1], tw + 16.0, th + 12.0, 6.0)
                {
                    let mut bg_paint = Paint {
                        anti_alias: true,
                        ..Default::default()
                    };
                    // Pick high-contrast backdrop depending on text brightness
                    let luma = (ann.color.r as u32 * 77
                        + ann.color.g as u32 * 150
                        + ann.color.b as u32 * 29)
                        >> 8;
                    if luma > 160 {
                        bg_paint.set_color(Color::from_rgba8(17, 24, 39, 225));
                    } else {
                        bg_paint.set_color(Color::from_rgba8(255, 255, 255, 235));
                    }
                    pixmap.fill_path(
                        &path,
                        &bg_paint,
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                    let border_stroke = Stroke {
                        width: 1.5,
                        ..Default::default()
                    };
                    pixmap.stroke_path(
                        &path,
                        &paint,
                        &border_stroke,
                        Transform::identity(),
                        None,
                    );
                }
            }
        }

        AnnotationKind::StepBadge { center, radius, .. } => {
            if let Some(path) = PathBuilder::from_circle(center[0], center[1], *radius) {
                pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
                let mut white_paint = Paint {
                    anti_alias: true,
                    ..Default::default()
                };
                white_paint.set_color(Color::WHITE);
                let ring = Stroke {
                    width: 2.0,
                    ..Default::default()
                };
                pixmap.stroke_path(&path, &white_paint, &ring, Transform::identity(), None);
            }
        }

        AnnotationKind::Blur { .. } => {}
    }
}

fn build_rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    if w <= 0.5 || h <= 0.5 {
        return None;
    }
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    if r <= 0.5 {
        let rect = Rect::from_xywh(x, y, w, h)?;
        return Some(PathBuilder::from_rect(rect));
    }
    let k = 0.552_284_8 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(
        x + w,
        y + h - r + k,
        x + w - r + k,
        y + h,
        x + w - r,
        y + h,
    );
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

pub fn apply_pixelate(img: &mut RgbaImage, min: [f32; 2], max: [f32; 2], block_size: u32) {
    let w = img.width();
    let h = img.height();
    let x0 = (min[0].min(max[0]).floor() as i32).clamp(0, w as i32) as u32;
    let y0 = (min[1].min(max[1]).floor() as i32).clamp(0, h as i32) as u32;
    let x1 = (min[0].max(max[0]).ceil() as i32).clamp(0, w as i32) as u32;
    let y1 = (min[1].max(max[1]).ceil() as i32).clamp(0, h as i32) as u32;
    if x1 <= x0 || y1 <= y0 {
        return;
    }

    let bs = block_size.max(2);
    let mut by = y0;
    while by < y1 {
        let by_end = (by + bs).min(y1);
        let mut bx = x0;
        while bx < x1 {
            let bx_end = (bx + bs).min(x1);
            let mut sr = 0u64;
            let mut sg = 0u64;
            let mut sb = 0u64;
            let mut sa = 0u64;
            let mut count = 0u64;

            for y in by..by_end {
                for x in bx..bx_end {
                    let p = img.get_pixel(x, y);
                    sr += p[0] as u64;
                    sg += p[1] as u64;
                    sb += p[2] as u64;
                    sa += p[3] as u64;
                    count += 1;
                }
            }
            if count > 0 {
                let avg = image::Rgba([
                    (sr / count) as u8,
                    (sg / count) as u8,
                    (sb / count) as u8,
                    (sa / count) as u8,
                ]);
                for y in by..by_end {
                    for x in bx..bx_end {
                        img.put_pixel(x, y, avg);
                    }
                }
            }
            bx = bx_end;
        }
        by = by_end;
    }
}

fn measure_text(font: &FontArc, text: &str, font_size: f32) -> (f32, f32) {
    let scaled = font.as_scaled(PxScale::from(font_size));
    let mut width = 0.0f32;
    let mut prev = None;
    for ch in text.chars() {
        let gid = font.glyph_id(ch);
        if let Some(p) = prev {
            width += scaled.kern(p, gid);
        }
        width += scaled.h_advance(gid);
        prev = Some(gid);
    }
    let height = scaled.ascent() - scaled.descent();
    (width, height)
}

fn measure_multiline_text(font: &FontArc, text: &str, font_size: f32) -> (f32, f32) {
    let scaled = font.as_scaled(PxScale::from(font_size));
    let line_h = scaled.height() + scaled.line_gap();
    let mut max_w = 24.0f32;
    let lines: Vec<&str> = if text.is_empty() {
        vec![" "]
    } else {
        text.lines().collect()
    };
    for line in &lines {
        let (w, _) = measure_text(font, line, font_size);
        max_w = max_w.max(w);
    }
    (max_w, (lines.len() as f32) * line_h)
}

fn draw_multiline_text(
    img: &mut RgbaImage,
    font: &FontArc,
    text: &str,
    x: f32,
    y: f32,
    font_size: f32,
    color: RgbaColor,
) {
    let scale = PxScale::from(font_size);
    let scaled = font.as_scaled(scale);
    let line_h = scaled.height() + scaled.line_gap();
    let img_w = img.width() as i32;
    let img_h = img.height() as i32;

    for (line_idx, line) in text.lines().enumerate() {
        let mut pen_x = x;
        let baseline_y = y + scaled.ascent() + (line_idx as f32) * line_h;
        let mut prev = None;

        for ch in line.chars() {
            let gid = font.glyph_id(ch);
            if let Some(p) = prev {
                pen_x += scaled.kern(p, gid);
            }
            let glyph = gid.with_scale_and_position(scale, ab_glyph::point(pen_x, baseline_y));
            if let Some(outlined) = font.outline_glyph(glyph) {
                let bounds = outlined.px_bounds();
                outlined.draw(|gx, gy, cov| {
                    let px = bounds.min.x as i32 + gx as i32;
                    let py = bounds.min.y as i32 + gy as i32;
                    if px >= 0 && px < img_w && py >= 0 && py < img_h {
                        let alpha = (cov * (color.a as f32 / 255.0)).clamp(0.0, 1.0);
                        if alpha > 0.004 {
                            let dst = img.get_pixel_mut(px as u32, py as u32);
                            let inv = 1.0 - alpha;
                            dst[0] = (color.r as f32 * alpha + dst[0] as f32 * inv) as u8;
                            dst[1] = (color.g as f32 * alpha + dst[1] as f32 * inv) as u8;
                            dst[2] = (color.b as f32 * alpha + dst[2] as f32 * inv) as u8;
                            dst[3] = 255;
                        }
                    }
                });
            }
            pen_x += scaled.h_advance(gid);
            prev = Some(gid);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn test_render_arrow_and_blur() {
        let mut base = RgbaImage::from_pixel(200, 200, Rgba([240, 240, 240, 255]));
        for y in 20..60 {
            for x in 20..60 {
                let v = if (x + y) % 2 == 0 { 0 } else { 255 };
                base.put_pixel(x, y, Rgba([v, v, v, 255]));
            }
        }
        let anns = vec![
            Annotation {
                id: 1,
                color: RgbaColor::RED,
                stroke_width: 4.0,
                kind: AnnotationKind::Arrow {
                    start: [10.0, 100.0],
                    end: [180.0, 100.0],
                },
            },
            Annotation {
                id: 2,
                color: RgbaColor::BLACK,
                stroke_width: 1.0,
                kind: AnnotationKind::Blur {
                    min: [20.0, 20.0],
                    max: [60.0, 60.0],
                    block_size: 10,
                },
            },
        ];
        let out = render_annotated(&base, &anns);
        // Arrow middle should now be red
        let mid = out.get_pixel(90, 100);
        assert!(mid[0] > 200 && mid[1] < 100);
        // Blurred checkerboard should average near mid-gray (~127)
        let blurred = out.get_pixel(25, 25);
        assert!(blurred[0] > 100 && blurred[0] < 155);
    }
}
