//! Local cover thumbnails for fast list loading.
//!
//! Format notes (see docs/formats.md):
//! - List thumbs: JPEG q=72, width 192 — small, universal, WebView-safe
//! - Source wallpapers: WebP/AVIF stills; H.264/H.265 video

use std::path::{Path, PathBuf};

use image::imageops::FilterType;
use image::ImageFormat;

pub const THUMB_W: u32 = 256;

pub fn thumb_dir() -> PathBuf {
    crate::paths::thumb_dir()
}

fn hash_name(src: &str) -> String {
    crate::paths::hash_name(src)
}

pub fn thumb_path_for(src: &str) -> PathBuf {
    thumb_dir().join(hash_name(src))
}

/// Generate (or reuse) a JPEG thumbnail for an image path.
pub fn ensure_image_thumb(src: &str) -> Option<String> {
    let src_p = Path::new(src);
    if !src_p.is_file() {
        return None;
    }
    let dest = thumb_path_for(src);
    if dest.is_file() {
        // Reuse if source not newer than thumb
        if let (Ok(ts), Ok(tt)) = (src_p.metadata(), dest.metadata()) {
            if let (Some(s), Some(t)) = (ts.modified().ok(), tt.modified().ok()) {
                if t >= s {
                    return Some(dest.to_string_lossy().to_string());
                }
            }
        }
    }
    let _ = std::fs::create_dir_all(thumb_dir());
    let img = image::open(src).ok()?;
    let thumb = img.resize(THUMB_W, THUMB_W * 2, FilterType::Triangle); // keep some height
    let thumb = thumb.crop_imm(0, 0, thumb.width(), thumb.width() * 9 / 16); // 16:9 crop
    // encode JPEG
    thumb
        .save_with_format(&dest, ImageFormat::Jpeg)
        .ok()?;
    Some(dest.to_string_lossy().to_string())
}

/// Best-effort video cover via ffmpeg first frame.
pub fn ensure_video_thumb(src: &str) -> Option<String> {
    let src_p = Path::new(src);
    if !src_p.is_file() {
        return None;
    }
    let dest = thumb_path_for(src);
    if dest.is_file() {
        if let (Ok(ts), Ok(tt)) = (src_p.metadata(), dest.metadata()) {
            if let (Some(s), Some(t)) = (ts.modified().ok(), tt.modified().ok()) {
                if t >= s {
                    return Some(dest.to_string_lossy().to_string());
                }
            }
        }
    }
    let _ = std::fs::create_dir_all(thumb_dir());
    let tmp = thumb_dir().join(format!("tmp_{}", hash_name(src)));
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-i",
            src,
            "-vframes",
            "1",
            "-vf",
            &format!("scale={THUMB_W}:-2"),
            "-q:v",
            "4",
            &tmp.to_string_lossy(),
        ])
        .output()
        .ok()?;
    if !status.status.success() {
        return None;
    }
    // re-encode to jpeg 16:9 if needed
    if let Ok(img) = image::open(&tmp) {
        let h = img.width() * 9 / 16;
        let cropped = img.crop_imm(0, 0, img.width(), h.min(img.height()));
        let _ = cropped.save_with_format(&dest, ImageFormat::Jpeg);
        let _ = std::fs::remove_file(&tmp);
        if dest.is_file() {
            return Some(dest.to_string_lossy().to_string());
        }
    }
    if tmp.exists() {
        let _ = std::fs::rename(&tmp, &dest);
        return Some(dest.to_string_lossy().to_string());
    }
    None
}

pub fn ensure_thumb(src: &str, kind: &str) -> Option<String> {
    if kind == "video" {
        ensure_video_thumb(src).or_else(|| None)
    } else {
        ensure_image_thumb(src)
    }
}
