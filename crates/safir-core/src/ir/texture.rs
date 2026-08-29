//! Texture node of the IR.

use serde::{Deserialize, Serialize};

/// How many frames a texture spans (animated textures in Java are vertical strips).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct FrameInfo {
    /// Number of frames in the strip.
    pub count: u32,
    /// Optional per-frame duration overrides (.mcmeta `frames`).
    pub durations_ms: Vec<u64>,
    /// Whether the animation should restart after its final frame.
    pub interpolate: bool,
}

/// A texture referenced by models, glyphs or GUIs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct TextureIr {
    /// Logical id (`minecraft:item/ruby`).
    pub id: String,
    /// Path of the original PNG inside the source pack.
    pub source_path: String,
    /// Width in pixels (filled after validation with the `image` crate).
    pub width: Option<u32>,
    /// Height in pixels.
    pub height: Option<u32>,
    /// True when the PNG has non-opaque alpha somewhere.
    pub has_alpha: Option<bool>,
    /// Present for vertically-stripped animated textures (.mcmeta).
    pub frames: Option<FrameInfo>,
    /// SHA-256 of the source bytes; dedup key for the optimizer.
    pub content_hash: String,
    /// Origin marker, e.g. `vanilla`, `craftengine`, `bettermodels`.
    pub source: String,
}

impl TextureIr {
    /// Build metadata for a raw texture file (hash only; dimensions are
    /// filled later by [`crate::analyzer`] using the image decoder).
    #[must_use]
    pub fn from_pack(path: &str, bytes: &[u8], source: &str) -> Self {
        Self {
            id: crate::ir::normalize_texture_reference(path, "minecraft")
                .replace("minecraft:textures/", "minecraft:")
                .split('/')
                .collect::<Vec<_>>()
                .join("/"),
            source_path: path.to_string(),
            content_hash: crate::util::sha256_hex(bytes),
            source: source.to_string(),
            ..Default::default()
        }
    }
}
