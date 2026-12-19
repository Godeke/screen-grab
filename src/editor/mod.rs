pub mod render;

use crate::model::{Annotation, AnnotationKind, RgbaColor};
use image::RgbaImage;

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

pub struct EditorDocument {
    pub capture_id: String,
    pub source_title: String,
    pub base_image: RgbaImage,
    pub annotations: Vec<Annotation>,
    pub undo_stack: Vec<Vec<Annotation>>,
    pub redo_stack: Vec<Vec<Annotation>>,
    pub selected_id: Option<u64>,
    pub next_ann_id: u64,
    pub next_step_number: u32,
    pub dirty: bool,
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
            base_image,
            annotations,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            selected_id: None,
            next_ann_id,
            next_step_number,
            dirty: false,
            texture_dirty: true,
        }
    }

    pub fn push_undo_snapshot(&mut self) {
        self.undo_stack.push(self.annotations.clone());
        if self.undo_stack.len() > 60 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    pub fn undo(&mut self) -> bool {
        if let Some(prev) = self.undo_stack.pop() {
            self.redo_stack.push(self.annotations.clone());
            self.annotations = prev;
            self.selected_id = None;
            self.dirty = true;
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        if let Some(next) = self.redo_stack.pop() {
            self.undo_stack.push(self.annotations.clone());
            self.annotations = next;
            self.selected_id = None;
            self.dirty = true;
            true
        } else {
            false
        }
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

    /// Applies an image-space crop rectangle, cropping `base_image` and translating annotations.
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
        let cw = x1 - x0;
        let ch = y1 - y0;
        let cropped = image::imageops::crop_imm(&self.base_image, x0, y0, cw, ch).to_image();
        self.base_image = cropped;
        for ann in &mut self.annotations {
            ann.translate(-(x0 as f32), -(y0 as f32));
        }
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.dirty = true;
        self.texture_dirty = true;
        true
    }
}
