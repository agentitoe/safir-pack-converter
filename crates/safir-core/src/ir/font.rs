//! Glyph/font and nameplate layout IR.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct GlyphDefinition {
    pub codepoint: u32,
    pub texture: GlyphTexture,
    pub width: u32,
    pub height: u32,
    pub ascent: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub advance: Option<i32>,
    pub source: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct GlyphTexture {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell: Option<[u32; 2]>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct GlyphFont {
    pub id: String,
    pub glyphs: indexmap::IndexMap<String, GlyphDefinition>,
    pub source: String,
    #[serde(default, skip_serializing_if = "indexmap::IndexMap::is_empty")]
    pub remapped_codepoints: indexmap::IndexMap<String, String>,
}
impl GlyphFont {
    #[must_use]
    pub fn duplicate_codepoints(&self) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        self.glyphs
            .keys()
            .filter(|k| !seen.insert((*k).clone()))
            .cloned()
            .collect()
    }
    pub fn remap_conflict(&mut self, key: &str) -> Option<String> {
        if !self.glyphs.contains_key(key) {
            return None;
        }
        let mut cp = 0xE000;
        while self.glyphs.contains_key(&format!("{cp:X}")) {
            cp += 1
        }
        let new_key = format!("{cp:X}");
        if let Some(mut g) = self.glyphs.shift_remove(key) {
            g.codepoint = cp;
            self.glyphs.insert(new_key.clone(), g);
            self.remapped_codepoints.insert(key.into(), new_key.clone());
            Some(new_key)
        } else {
            None
        }
    }
}

/// Horizontal alignment for a rendered nameplate component.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TextAlignment {
    #[default]
    Left,
    Center,
    Right,
}
/// A layout component backed by text, glyphs, or an image.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct NameplateComponent {
    pub id: String,
    pub texture: Option<GlyphTexture>,
    pub text: Option<String>,
    pub offset: [i32; 2],
    pub scale: [f32; 2],
    pub alignment: TextAlignment,
}
/// A complete nameplate layout.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct NameplateIr {
    pub id: String,
    pub components: Vec<NameplateComponent>,
    pub source: String,
}
