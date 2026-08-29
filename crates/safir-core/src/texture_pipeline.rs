//! Offline texture inspection and safe deduplication primitives.

use std::collections::BTreeMap;

use crate::error::Diagnostics;
use crate::pack::PackContext;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

/// Metadata extracted from a supported image.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextureMetadata {
    /// Pack-relative source path.
    pub path: String,
    /// Pixel width.
    pub width: u32,
    /// Pixel height.
    pub height: u32,
    /// Whether the image has an alpha channel or non-opaque pixels.
    pub has_alpha: bool,
    /// Number of vertical animation frames for a square-frame texture.
    pub frame_count: u32,
    /// Content hash used for deterministic deduplication.
    pub content_hash: String,
    /// Optional `.mcmeta` animation data.
    pub animation: Option<crate::ir::texture::FrameInfo>,
}

/// Result of inspecting all supported textures in a pack.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TextureReport {
    /// Metadata keyed by source path.
    pub textures: BTreeMap<String, TextureMetadata>,
    /// Paths that contain byte-identical content.
    pub duplicate_groups: Vec<Vec<String>>,
}

/// Inspect PNG/JPEG files in parallel and report malformed images as warnings.
#[must_use]
pub fn inspect(ctx: &PackContext, diagnostics: &Diagnostics) -> TextureReport {
    let files: Vec<_> = ctx
        .iter()
        .filter(|file| {
            file.path.ends_with(".png")
                || file.path.ends_with(".jpg")
                || file.path.ends_with(".jpeg")
        })
        .collect();
    let results: Vec<_> = files
        .par_iter()
        .map(|file| inspect_file(&file.path, &file.bytes))
        .collect();
    let mut report = TextureReport::default();
    let metadata_files: BTreeMap<String, Vec<u8>> = ctx
        .iter()
        .filter(|file| {
            file.path.ends_with(".png.mcmeta")
                || file.path.ends_with(".jpg.mcmeta")
                || file.path.ends_with(".jpeg.mcmeta")
        })
        .map(|file| (file.path, file.bytes))
        .collect();
    for result in results {
        match result {
            Ok(metadata) => {
                let mut metadata = metadata;
                let meta_path = format!("{}.mcmeta", metadata.path);
                metadata.animation = metadata_files
                    .get(&meta_path)
                    .and_then(|bytes| parse_mcmeta(bytes, metadata.frame_count, diagnostics));
                report.textures.insert(metadata.path.clone(), metadata);
            }
            Err((path, message)) => {
                diagnostics.warn("textures", "invalid_image", format!("{path}: {message}"))
            }
        }
    }
    let mut by_hash: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for metadata in report.textures.values() {
        by_hash
            .entry(metadata.content_hash.clone())
            .or_default()
            .push(metadata.path.clone());
    }
    report.duplicate_groups = by_hash
        .into_values()
        .filter(|group| group.len() > 1)
        .collect();
    report
}

fn inspect_file(
    path: &str,
    bytes: &[u8],
) -> std::result::Result<TextureMetadata, (String, String)> {
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| (path.into(), error.to_string()))?;
    let image = reader
        .decode()
        .map_err(|error| (path.into(), error.to_string()))?;
    let rgba = image.to_rgba8();
    let has_alpha = rgba.pixels().any(|pixel| pixel.0[3] < u8::MAX);
    let frame_count = if image.height() >= image.width() && image.height() % image.width() == 0 {
        image.height() / image.width()
    } else {
        1
    };
    Ok(TextureMetadata {
        path: path.into(),
        width: image.width(),
        height: image.height(),
        has_alpha,
        frame_count,
        content_hash: crate::util::sha256_hex(bytes),
        animation: None,
    })
}

fn parse_mcmeta(
    bytes: &[u8],
    detected_frames: u32,
    diagnostics: &Diagnostics,
) -> Option<crate::ir::texture::FrameInfo> {
    let value: serde_json::Value = match serde_json::from_slice(bytes) {
        Ok(value) => value,
        Err(error) => {
            diagnostics.warn("textures", "invalid_mcmeta", error.to_string());
            return None;
        }
    };
    let animation = value
        .get("animation")
        .and_then(serde_json::Value::as_object)?;
    let interpolate = animation
        .get("interpolate")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let explicit_frames = animation
        .get("frames")
        .and_then(serde_json::Value::as_array);
    let count = explicit_frames
        .map_or(detected_frames.max(1), |frames| frames.len() as u32)
        .max(1);
    let default_duration = animation
        .get("frametime")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(1)
        * 50;
    let durations_ms = explicit_frames
        .map(|frames| {
            frames
                .iter()
                .map(|frame| {
                    frame
                        .as_object()
                        .and_then(|object| object.get("time"))
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(default_duration / 50)
                        * 50
                })
                .collect()
        })
        .unwrap_or_else(|| vec![default_duration; count as usize]);
    Some(crate::ir::texture::FrameInfo {
        count,
        durations_ms,
        interpolate,
    })
}

/// Copy an image while preserving its original bytes; useful for future optimization stages.
///
/// This intentionally performs no lossy transformation in Phase 3.
#[must_use]
pub fn preserve_original(ctx: &PackContext, path: &str) -> Option<Vec<u8>> {
    ctx.get(path).map(|file| file.bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_alpha_and_vertical_frames() {
        let mut bytes = Vec::new();
        let mut image = image::RgbaImage::new(2, 4);
        image.put_pixel(0, 0, image::Rgba([255, 0, 0, 128]));
        image::DynamicImage::ImageRgba8(image)
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        let metadata = inspect_file("sprite.png", &bytes).unwrap();
        assert!(metadata.has_alpha);
        assert_eq!(metadata.frame_count, 2);
    }

    #[test]
    fn parses_explicit_frame_times() {
        let diagnostics = Diagnostics::new();
        let meta = br#"{"animation":{"frametime":3,"frames":[0,{"index":1,"time":5}],"interpolate":true}}"#;
        let frames = parse_mcmeta(meta, 2, &diagnostics).unwrap();
        assert_eq!(frames.count, 2);
        assert_eq!(frames.durations_ms, vec![150, 250]);
        assert!(frames.interpolate);
    }
}
