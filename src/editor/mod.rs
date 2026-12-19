pub mod render;

use crate::model::{Annotation, AnnotationKind, RgbaColor};
use image::RgbaImage;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorTool {
    Select,
    Arrow,
    Rect,
    Ellipse,
    Line,
    Highlight,
    Freehand,
    Text,
    StepBadge,
    Blur,
    Crop,
}

impl EditorTool {
    pub fn label(self) -> &'static str {
        match self {
            EditorTool::Select => "Select (V)",
            EditorTool::Arrow => "Arrow (A)",
            EditorTool::Rect => "Box (R)",
            EditorTool::Ellipse => "Oval (E)",
            EditorTool::Line => "Line (L)",
            EditorTool::Highlight => "Highlight (H)",
            EditorTool::Freehand => "Pen (P)",
            EditorTool::Text => "Text (T)",
            EditorTool::StepBadge => "Step (N)",
            EditorTool::Blur => "Blur (B)",
            EditorTool::Crop => "Crop (C)",
        }
    }

    pub fn short_name(self) -> &'static str {
        match self {
            EditorTool::Select => "Select",
            EditorTool::Arrow => "Arrow",
            EditorTool::Rect => "Box",
            EditorTool::Ellipse => "Oval",
            EditorTool::Line => "Line",
            EditorTool::Highlight => "Highlight",
            EditorTool::Freehand => "Pen",
            EditorTool::Text => "Text",
            EditorTool::StepBadge => "Step",
            EditorTool::Blur => "Blur",
            EditorTool::Crop => "Crop",
        }
    }

    pub fn all() -> [EditorTool; 11] {
        [
            EditorTool::Select,
            EditorTool::Arrow,
            EditorTool::Rect,
            EditorTool::Ellipse,
            EditorTool::Line,
            EditorTool::Highlight,
            EditorTool::Freehand,
            EditorTool::Text,
            EditorTool::StepBadge,
            EditorTool::Blur,
            EditorTool::Crop,
        ]
    }
}

/// Immutable snapshot of a document's full state (base image + annotations).
/// Using `Arc<RgbaImage>` keeps annotation-only snapshots virtually zero-cost while enabling full
/// lossless undo/redo across crops for the lifetime of the app session.
#[derive(Clone)]
pub struct DocumentSnapshot {
    pub base_image: Arc<RgbaImage>,
    pub annotations: Vec<Annotation>,
    pub next_step_number: u32,
}

#[derive(Clone, Default)]
pub struct DocumentHistory {
    pub undo_stack: Vec<DocumentSnapshot>,
    pub redo_stack: Vec<DocumentSnapshot>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UndoResult {
    pub image_changed: bool,
}

pub struct EditorDocument {
    pub capture_id: String,
    pub source_title: String,
    pub base_image: Arc<RgbaImage>,
    pub annotations: Vec<Annotation>,
    pub undo_stack: Vec<DocumentSnapshot>,
    pub redo_stack: Vec<DocumentSnapshot>,
    pub selected_id: Option<u64>,
    pub next_ann_id: u64,
    pub next_step_number: u32,
    pub dirty: bool,
    pub image_dirty: bool,
    pub texture_dirty: bool,
}

impl EditorDocument {
    pub fn new(
        capture_id: String,
        source_title: String,
        base_image: RgbaImage,
        annotations: Vec<Annotation>,
    ) -> Self {
        let next_ann_id = annotations.iter().map(|a| a.id).max().unwrap_or(0) + 1;
        let next_step_number = annotations
            .iter()
            .filter_map(|a| match a.kind {
                AnnotationKind::StepBadge { number, .. } => Some(number),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;
        Self {
            capture_id,
            source_title,
            base_image: Arc::new(base_image),
            annotations,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            selected_id: None,
            next_ann_id,
            next_step_number,
            dirty: false,
            image_dirty: false,
            texture_dirty: true,
        }
    }

    pub fn snapshot(&self) -> DocumentSnapshot {
        DocumentSnapshot {
            base_image: Arc::clone(&self.base_image),
            annotations: self.annotations.clone(),
            next_step_number: self.next_step_number,
        }
    }

    pub fn push_undo_snapshot(&mut self) {
        self.undo_stack.push(self.snapshot());
        self.redo_stack.clear();
    }

    pub fn push_custom_undo_snapshot(&mut self, snapshot: DocumentSnapshot) {
        self.undo_stack.push(snapshot);
        self.redo_stack.clear();
    }

    pub fn take_history(&mut self) -> DocumentHistory {
        DocumentHistory {
            undo_stack: std::mem::take(&mut self.undo_stack),
            redo_stack: std::mem::take(&mut self.redo_stack),
        }
    }

    pub fn restore_history(&mut self, history: DocumentHistory) {
        self.undo_stack = history.undo_stack;
        self.redo_stack = history.redo_stack;
    }

    pub fn undo(&mut self) -> Option<UndoResult> {
        let prev = self.undo_stack.pop()?;
        let current = self.snapshot();
        self.redo_stack.push(current);

        let image_changed = !Arc::ptr_eq(&self.base_image, &prev.base_image);
        self.base_image = prev.base_image;
        self.annotations = prev.annotations;
        self.next_step_number = prev.next_step_number;
        self.selected_id = None;
        self.dirty = true;
        if image_changed {
            self.image_dirty = true;
            self.texture_dirty = true;
        }
        Some(UndoResult { image_changed })
    }

    pub fn redo(&mut self) -> Option<UndoResult> {
        let next = self.redo_stack.pop()?;
        let current = self.snapshot();
        self.undo_stack.push(current);

        let image_changed = !Arc::ptr_eq(&self.base_image, &next.base_image);
        self.base_image = next.base_image;
        self.annotations = next.annotations;
        self.next_step_number = next.next_step_number;
        self.selected_id = None;
        self.dirty = true;
        if image_changed {
            self.image_dirty = true;
            self.texture_dirty = true;
        }
        Some(UndoResult { image_changed })
    }

    pub fn add_annotation(&mut self, color: RgbaColor, stroke_width: f32, kind: AnnotationKind) -> u64 {
        self.push_undo_snapshot();
        let id = self.next_ann_id;
        self.next_ann_id += 1;
        if let AnnotationKind::StepBadge { number, .. } = kind {
            self.next_step_number = self.next_step_number.max(number + 1);
        }
        self.annotations.push(Annotation {
            id,
            color,
            stroke_width,
            kind,
        });
        self.selected_id = Some(id);
        self.dirty = true;
        id
    }

    pub fn delete_selected(&mut self) -> bool {
        if let Some(sel_id) = self.selected_id {
            if let Some(pos) = self.annotations.iter().position(|a| a.id == sel_id) {
                self.push_undo_snapshot();
                self.annotations.remove(pos);
                self.selected_id = None;
                self.dirty = true;
                return true;
            }
        }
        false
    }

    pub fn set_selected_color(&mut self, color: RgbaColor, push_undo: bool) -> bool {
        let Some(id) = self.selected_id else {
            return false;
        };
        let Some(pos) = self.annotations.iter().position(|a| a.id == id) else {
            return false;
        };
        if self.annotations[pos].color == color {
            return false;
        }
        if push_undo {
            self.push_undo_snapshot();
        }
        self.annotations[pos].color = color;
        self.dirty = true;
        true
    }

    pub fn set_selected_stroke_width(&mut self, width: f32, push_undo: bool) -> bool {
        let Some(id) = self.selected_id else {
            return false;
        };
        let Some(pos) = self.annotations.iter().position(|a| a.id == id) else {
            return false;
        };
        if (self.annotations[pos].stroke_width - width).abs() < 0.01 {
            return false;
        }
        if push_undo {
            self.push_undo_snapshot();
        }
        self.annotations[pos].stroke_width = width;
        self.dirty = true;
        true
    }

    pub fn hit_test(&self, pt: [f32; 2], tolerance: f32) -> Option<u64> {
        for ann in self.annotations.iter().rev() {
            let (min, max) = ann.bounding_box();
            let pad = tolerance.max(ann.stroke_width * 0.75 + 4.0);
            if pt[0] >= min[0] - pad
                && pt[0] <= max[0] + pad
                && pt[1] >= min[1] - pad
                && pt[1] <= max[1] + pad
            {
                return Some(ann.id);
            }
        }
        None
    }

    pub fn selected_mut(&mut self) -> Option<&mut Annotation> {
        let id = self.selected_id?;
        self.annotations.iter_mut().find(|a| a.id == id)
    }

    pub fn flattened_image(&self) -> RgbaImage {
        render::render_annotated(&self.base_image, &self.annotations)
    }

    /// Applies an image-space crop rectangle, cropping `base_image` and translating annotations,
    /// while preserving full undo/redo history so the crop can be undone at any time.
    pub fn apply_crop(&mut self, min: [f32; 2], max: [f32; 2]) -> bool {
        let w = self.base_image.width();
        let h = self.base_image.height();
        let x0 = (min[0].min(max[0]).round() as i32).clamp(0, w as i32) as u32;
        let y0 = (min[1].min(max[1]).round() as i32).clamp(0, h as i32) as u32;
        let x1 = (min[0].max(max[0]).round() as i32).clamp(0, w as i32) as u32;
        let y1 = (min[1].max(max[1]).round() as i32).clamp(0, h as i32) as u32;
        if x1 <= x0 + 4 || y1 <= y0 + 4 {
            return false;
        }

        // Snapshot full pre-crop state (original Arc<RgbaImage> + unshifted annotations)
        self.push_undo_snapshot();

        let cw = x1 - x0;
        let ch = y1 - y0;
        let cropped = image::imageops::crop_imm(self.base_image.as_ref(), x0, y0, cw, ch).to_image();
        self.base_image = Arc::new(cropped);
        for ann in &mut self.annotations {
            ann.translate(-(x0 as f32), -(y0 as f32));
        }
        self.dirty = true;
        self.image_dirty = true;
        self.texture_dirty = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn test_crop_undo_and_redo_preserves_image_and_annotations() {
        let mut img = RgbaImage::new(200, 120);
        for y in 0..120 {
            for x in 0..200 {
                img.put_pixel(x, y, Rgba([x as u8, y as u8, 100, 255]));
            }
        }
        let orig_pixels = img.as_raw().clone();

        let mut doc = EditorDocument::new("cap1".into(), "Test".into(), img, Vec::new());
        doc.add_annotation(
            RgbaColor::RED,
            4.0,
            AnnotationKind::Arrow {
                start: [50.0, 40.0],
                end: [120.0, 90.0],
            },
        );
        assert_eq!(doc.annotations.len(), 1);

        // Apply crop [20..150, 10..100] => 130x90
        assert!(doc.apply_crop([20.0, 10.0], [150.0, 100.0]));
        assert_eq!(doc.base_image.width(), 130);
        assert_eq!(doc.base_image.height(), 90);
        assert!(doc.image_dirty);

        // Annotation coordinates were translated by (-20, -10)
        match doc.annotations[0].kind {
            AnnotationKind::Arrow { start, end } => {
                assert_eq!(start, [30.0, 30.0]);
                assert_eq!(end, [100.0, 80.0]);
            }
            _ => panic!("Expected Arrow"),
        }

        // Add another annotation after crop
        doc.add_annotation(
            RgbaColor::BLUE,
            3.0,
            AnnotationKind::StepBadge {
                center: [15.0, 15.0],
                number: 1,
                radius: 16.0,
            },
        );
        assert_eq!(doc.annotations.len(), 2);

        // Undo 1: removes post-crop badge, image stays cropped
        let u1 = doc.undo().expect("undo 1");
        assert!(!u1.image_changed);
        assert_eq!(doc.annotations.len(), 1);
        assert_eq!(doc.base_image.width(), 130);

        // Undo 2: undoes crop -> restores original 200x120 image & pre-crop arrow coordinates!
        let u2 = doc.undo().expect("undo 2");
        assert!(u2.image_changed);
        assert_eq!(doc.base_image.width(), 200);
        assert_eq!(doc.base_image.height(), 120);
        assert_eq!(doc.base_image.as_raw(), &orig_pixels);
        match doc.annotations[0].kind {
            AnnotationKind::Arrow { start, end } => {
                assert_eq!(start, [50.0, 40.0]);
                assert_eq!(end, [120.0, 90.0]);
            }
            _ => panic!("Expected Arrow"),
        }

        // Undo 3: undoes initial arrow -> empty annotations
        let u3 = doc.undo().expect("undo 3");
        assert!(!u3.image_changed);
        assert!(doc.annotations.is_empty());

        // Redo back through arrow + crop + badge
        assert!(!doc.redo().unwrap().image_changed);
        assert!(doc.redo().unwrap().image_changed);
        assert_eq!(doc.base_image.width(), 130);
        assert_eq!(doc.base_image.height(), 90);
        assert!(!doc.redo().unwrap().image_changed);
        assert_eq!(doc.annotations.len(), 2);
    }

    #[test]
    fn test_color_and_stroke_edits_are_undoable() {
        let img = RgbaImage::new(100, 100);
        let mut doc = EditorDocument::new("cap2".into(), "Test".into(), img, Vec::new());
        doc.add_annotation(
            RgbaColor::RED,
            4.0,
            AnnotationKind::Line {
                start: [10.0, 10.0],
                end: [80.0, 80.0],
            },
        );
        assert!(doc.set_selected_color(RgbaColor::GREEN, true));
        assert!(doc.set_selected_stroke_width(10.0, true));
        assert_eq!(doc.annotations[0].color, RgbaColor::GREEN);
        assert_eq!(doc.annotations[0].stroke_width, 10.0);

        doc.undo().unwrap();
        assert_eq!(doc.annotations[0].stroke_width, 4.0);
        doc.undo().unwrap();
        assert_eq!(doc.annotations[0].color, RgbaColor::RED);
    }
}
