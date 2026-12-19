use crate::model::{Annotation, CaptureMetadata, CaptureMode};
use chrono::Local;
use image::{RgbaImage, imageops::FilterType};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct LibraryEntry {
    pub meta: CaptureMetadata,
    pub image_path: PathBuf,
    pub meta_path: PathBuf,
    pub thumb_path: PathBuf,
}

pub struct CaptureLibrary {
    pub root_dir: PathBuf,
    pub entries: Vec<LibraryEntry>,
}

impl CaptureLibrary {
    pub fn open(root_dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&root_dir);
        let _ = std::fs::create_dir_all(root_dir.join("thumbs"));
        let mut lib = Self {
            root_dir,
            entries: Vec::new(),
        };
        lib.reload();
        lib
    }

    pub fn reload(&mut self) {
        self.entries.clear();
        let Ok(read_dir) = std::fs::read_dir(&self.root_dir) else {
            return;
        };

        for entry in read_dir.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if !name.ends_with(".meta.json") {
                continue;
            }
            let Ok(raw) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Ok(meta) = serde_json::from_str::<CaptureMetadata>(&raw) else {
                continue;
            };
            let image_path = self.root_dir.join(format!("{}.png", meta.id));
            if !image_path.exists() {
                continue;
            }
            let thumb_path = self.root_dir.join("thumbs").join(format!("{}.png", meta.id));
            self.entries.push(LibraryEntry {
                meta,
                image_path,
                meta_path: path,
                thumb_path,
            });
        }

        // Newest captures first
        self.entries
            .sort_by(|a, b| b.meta.created_at.cmp(&a.meta.created_at));
    }

    /// Saves a freshly captured image to the library immediately (auto-save by default).
    pub fn save_new_capture(
        &mut self,
        img: &RgbaImage,
        mode: CaptureMode,
        source_title: String,
    ) -> Result<LibraryEntry, String> {
        let _ = std::fs::create_dir_all(&self.root_dir);
        let _ = std::fs::create_dir_all(self.root_dir.join("thumbs"));

        let now = Local::now();
        let base_id = now.format("%Y%m%d_%H%M%S_%3f").to_string();
        let mut id = base_id.clone();
        let mut suffix = 1u32;
        while self.root_dir.join(format!("{id}.png")).exists() {
            id = format!("{base_id}_{suffix}");
            suffix += 1;
        }

        let image_path = self.root_dir.join(format!("{id}.png"));
        let meta_path = self.root_dir.join(format!("{id}.meta.json"));
        let thumb_path = self.root_dir.join("thumbs").join(format!("{id}.png"));

        img.save(&image_path)
            .map_err(|e| format!("Failed to save capture PNG: {e}"))?;

        write_thumbnail(img, &thumb_path);

        let meta = CaptureMetadata {
            id,
            created_at: now,
            mode,
            source_title,
            width: img.width(),
            height: img.height(),
            tags: Vec::new(),
            annotations: Vec::new(),
        };

        let json = serde_json::to_string_pretty(&meta)
            .map_err(|e| format!("Failed to serialize metadata: {e}"))?;
        std::fs::write(&meta_path, json)
            .map_err(|e| format!("Failed to write metadata file: {e}"))?;

        let entry = LibraryEntry {
            meta,
            image_path,
            meta_path,
            thumb_path,
        };
        self.entries.insert(0, entry.clone());
        Ok(entry)
    }

    /// Persists updated non-destructive vector annotations and refreshes the cached thumbnail.
    pub fn save_annotations(
        &mut self,
        id: &str,
        annotations: &[Annotation],
        flattened_preview: Option<&RgbaImage>,
    ) -> Result<(), String> {
        let Some(entry) = self.entries.iter_mut().find(|e| e.meta.id == id) else {
            return Err("Capture not found in library".to_string());
        };
        entry.meta.annotations = annotations.to_vec();
        let json = serde_json::to_string_pretty(&entry.meta)
            .map_err(|e| format!("Failed to serialize metadata: {e}"))?;
        std::fs::write(&entry.meta_path, json)
            .map_err(|e| format!("Failed to save metadata: {e}"))?;

        if let Some(preview) = flattened_preview {
            write_thumbnail(preview, &entry.thumb_path);
        }
        Ok(())
    }

    /// Replaces the underlying image (e.g., after applying a Crop) and persists updated metadata.
    pub fn replace_base_image(
        &mut self,
        id: &str,
        img: &RgbaImage,
        annotations: &[Annotation],
        flattened_preview: Option<&RgbaImage>,
    ) -> Result<(), String> {
        let Some(entry) = self.entries.iter_mut().find(|e| e.meta.id == id) else {
            return Err("Capture not found in library".to_string());
        };
        img.save(&entry.image_path)
            .map_err(|e| format!("Failed to save cropped PNG: {e}"))?;
        entry.meta.width = img.width();
        entry.meta.height = img.height();
        entry.meta.annotations = annotations.to_vec();
        let json = serde_json::to_string_pretty(&entry.meta)
            .map_err(|e| format!("Failed to serialize metadata: {e}"))?;
        std::fs::write(&entry.meta_path, json)
            .map_err(|e| format!("Failed to save metadata: {e}"))?;
        write_thumbnail(flattened_preview.unwrap_or(img), &entry.thumb_path);
        Ok(())
    }

    pub fn load_image(&self, id: &str) -> Result<RgbaImage, String> {
        let Some(entry) = self.entries.iter().find(|e| e.meta.id == id) else {
            return Err("Capture not found".to_string());
        };
        image::open(&entry.image_path)
            .map(|d| d.to_rgba8())
            .map_err(|e| format!("Failed to read image: {e}"))
    }

    pub fn load_thumbnail(&self, id: &str) -> Option<RgbaImage> {
        let entry = self.entries.iter().find(|e| e.meta.id == id)?;
        if entry.thumb_path.exists() {
            if let Ok(img) = image::open(&entry.thumb_path) {
                return Some(img.to_rgba8());
            }
        }
        if let Ok(full) = image::open(&entry.image_path) {
            let rgba = full.to_rgba8();
            write_thumbnail(&rgba, &entry.thumb_path);
            return Some(make_thumbnail(&rgba));
        }
        None
    }

    pub fn delete(&mut self, id: &str) -> Result<(), String> {
        if let Some(pos) = self.entries.iter().position(|e| e.meta.id == id) {
            let entry = self.entries.remove(pos);
            let _ = std::fs::remove_file(&entry.image_path);
            let _ = std::fs::remove_file(&entry.meta_path);
            let _ = std::fs::remove_file(&entry.thumb_path);
        }
        Ok(())
    }

    pub fn reveal_in_explorer(&self, id: &str) {
        if let Some(entry) = self.entries.iter().find(|e| e.meta.id == id) {
            let _ = std::process::Command::new("explorer")
                .arg(format!("/select,{}", entry.image_path.display()))
                .spawn();
        }
    }

    pub fn open_library_folder(&self) {
        let _ = std::process::Command::new("explorer")
            .arg(&self.root_dir)
            .spawn();
    }
}

fn make_thumbnail(img: &RgbaImage) -> RgbaImage {
    let max_w = 240u32;
    let max_h = 150u32;
    let w = img.width().max(1);
    let h = img.height().max(1);
    let scale = (max_w as f32 / w as f32).min(max_h as f32 / h as f32).min(1.0);
    let tw = ((w as f32 * scale).round() as u32).max(1);
    let th = ((h as f32 * scale).round() as u32).max(1);
    image::imageops::resize(img, tw, th, FilterType::Triangle)
}

fn write_thumbnail(img: &RgbaImage, path: &Path) {
    let thumb = make_thumbnail(img);
    let _ = thumb.save(path);
}
