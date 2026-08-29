//! Safir intermediate representation (spec section 5).
//!
//! Everything flows through these types: adapters parse plugin-specific
//! formats *into* the IR, and generators consume the IR to emit Bedrock
//! resources. The IR never leaks plugin concepts (no `contents/` paths, no
//! BlockBench fields) so the same conversion rules apply to every source.

pub mod animation;
pub mod font;
pub mod geyser;
pub mod item;
pub mod model;
pub mod resource;
pub mod sound;
pub mod texture;

pub use animation::{AnimationIr, BoneKeyframes, Interpolation, KeyframeVec, LoopMode};
pub use font::{
    GlyphDefinition, GlyphFont, GlyphTexture, NameplateComponent, NameplateIr, TextAlignment,
};
pub use geyser::{DisplayEntityIr, DisplayEntityKind, GeyserMapping, GeyserPackMetadata};
pub use item::{ItemIr, ItemOverride};
pub use model::{
    Bone, BoxCube, DisplayTransform, ElementFace, ElementRotation, GeometryIr, JavaElement,
    JavaModel, ModelBasis,
};
pub use resource::{BlockIr, FurnitureIr, ResourceMetadata, UnknownResourceIr};
pub use sound::SoundIr;
pub use texture::TextureIr;

use crate::error::Diagnostics;
use indexmap::IndexMap;

/// Strong identifier for an asset inside a conversion run.
pub type AssetId = String;

/// Root of the IR for one conversion: the normalized pack content.
#[derive(Debug, Default, Clone)]
pub struct SafirIr {
    /// Textures indexed by logical id (`minecraft:block/stone`, custom ids).
    pub textures: IndexMap<AssetId, TextureIr>,
    /// Flat Java-style models indexed by model id.
    pub java_models: IndexMap<AssetId, JavaModel>,
    /// Rebuilt hierarchical geometries (from flat models or BlockBench-style input).
    pub geometries: IndexMap<AssetId, GeometryIr>,
    /// Items (Java preds → Bedrock attachable/rendertype mappings).
    pub items: IndexMap<AssetId, ItemIr>,
    /// Font → glyph tables.
    pub fonts: IndexMap<AssetId, GlyphFont>,
    /// Sound definitions.
    pub sounds: IndexMap<AssetId, SoundIr>,
    /// Normalized animation clips.
    pub animations: IndexMap<AssetId, AnimationIr>,
    /// Block definitions from plugin resources.
    pub blocks: IndexMap<AssetId, BlockIr>,
    /// Furniture definitions from plugin resources.
    pub furniture: IndexMap<AssetId, FurnitureIr>,
    /// Definitions that could not be classified but were preserved.
    pub unknown_resources: IndexMap<AssetId, UnknownResourceIr>,
    /// Nameplate layouts normalized from font/image configurations.
    pub nameplates: IndexMap<AssetId, NameplateIr>,
    /// Geyser mappings generated independently from Bedrock files.
    pub geyser_mappings: IndexMap<AssetId, GeyserMapping>,
    /// Display entities preserved for Geyser extensions.
    pub display_entities: IndexMap<AssetId, DisplayEntityIr>,
}

impl SafirIr {
    /// Count of all assets carried by this IR (used by reports/tests).
    #[must_use]
    pub fn total_assets(&self) -> usize {
        self.textures.len()
            + self.java_models.len()
            + self.geometries.len()
            + self.items.len()
            + self.fonts.len()
            + self.sounds.len()
            + self.animations.len()
            + self.blocks.len()
            + self.furniture.len()
            + self.unknown_resources.len()
    }

    /// Merge `other` into `self`; entries from `other` win on collision.
    ///
    /// Later adapters override earlier ones, matching how packs layer.
    pub fn merge(&mut self, other: SafirIr) {
        let Self {
            textures,
            java_models,
            geometries,
            items,
            fonts,
            sounds,
            animations,
            blocks,
            furniture,
            unknown_resources,
            nameplates,
            geyser_mappings,
            display_entities,
        } = other;
        self.textures.extend(textures);
        self.java_models.extend(java_models);
        self.geometries.extend(geometries);
        self.items.extend(items);
        self.fonts.extend(fonts);
        self.sounds.extend(sounds);
        self.animations.extend(animations);
        self.blocks.extend(blocks);
        self.furniture.extend(furniture);
        self.unknown_resources.extend(unknown_resources);
        self.nameplates.extend(nameplates);
        self.geyser_mappings.extend(geyser_mappings);
        self.display_entities.extend(display_entities);
    }
}

/// A referenced but not-yet-inlined Java model. Used when a parent chain is
/// unresolvable inside the pack (e.g. references `builtin/generated`), which
/// is normal and produces no diagnostic; truly unknown parents do warn.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UnresolvedParent {
    /// Model id that could not be found in the pack.
    pub id: String,
}

/// Resolve a Java model chain by walking parents up to a depth limit.
///
/// Returns the effective root model (closest ancestor without a resolvable
/// parent). Depth limit prevents pathological cycles.
#[must_use]
pub fn resolve_parent_chain<'a>(
    model: &'a JavaModel,
    registry: &'a IndexMap<AssetId, JavaModel>,
    diagnostics: Option<&Diagnostics>,
) -> &'a JavaModel {
    const MAX_DEPTH: usize = 32;
    let mut current = model;
    for _ in 0..MAX_DEPTH {
        let Some(parent_id) = current.parent.as_ref() else {
            break;
        };
        match registry.get(parent_id.as_str()) {
            Some(parent_model) => current = parent_model,
            None => {
                if let Some(d) = diagnostics {
                    d.warn(
                        "ir",
                        "unknown_parent_model",
                        format!(
                            "model '{}' references unknown parent '{parent_id}'",
                            model.id
                        ),
                    );
                }
                break;
            }
        }
    }
    current
}

/// Normalize any texture reference into an `AssetId`.
///
/// Accepts `"block/stone"`, `"minecraft:block/stone"` and
/// `"textures/block/stone.png"`, producing `"minecraft:block/stone"`. This is
/// the single place where Java path conventions are parsed into the IR.
#[must_use]
pub fn normalize_texture_reference(reference: &str, default_namespace: &str) -> String {
    let mut r = reference.trim().trim_start_matches("textures/");
    if r.ends_with(".png") {
        r = &r[..r.len() - ".png".len()];
    }
    if r.contains(':') {
        r.to_string()
    } else {
        format!("{default_namespace}:{r}")
    }
}

/// Convert an `AssetId` back into a Bedrock-safe texture file stem:
/// `:` → `_` (namespace separator is not valid in Bedrock texture names).
#[must_use]
pub fn bedrock_texture_name(id: &str) -> String {
    id.replace([':', '/', '.'], "_")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_texture_references() {
        assert_eq!(
            normalize_texture_reference("block/ruby", "minecraft"),
            "minecraft:block/ruby"
        );
        assert_eq!(
            normalize_texture_reference("minecraft:block/ruby", "x"),
            "minecraft:block/ruby"
        );
        assert_eq!(
            normalize_texture_reference("textures/item/custom.png", "minecraft"),
            "minecraft:item/custom"
        );
    }

    #[test]
    fn bedrock_names_are_sanitized() {
        assert_eq!(
            bedrock_texture_name("minecraft:item/ruby.v2"),
            "minecraft_item_ruby_v2"
        );
    }

    #[test]
    fn merge_later_wins() {
        let mut a = SafirIr::default();
        a.textures.insert(
            "t".into(),
            TextureIr {
                id: "t".into(),
                source_path: "old.png".into(),
                ..Default::default()
            },
        );
        let mut b = SafirIr::default();
        b.textures.insert(
            "t".into(),
            TextureIr {
                id: "t".into(),
                source_path: "new.png".into(),
                ..Default::default()
            },
        );
        a.merge(b);
        assert_eq!(a.textures["t"].source_path, "new.png");
    }

    #[test]
    fn parent_chain_warns_on_unknown() {
        let mut registry = IndexMap::new();
        let diagnostics = Diagnostics::new();
        let orphan = JavaModel {
            id: "m".into(),
            parent: Some("never/exists".into()),
            ..Default::default()
        };
        registry.insert("m".into(), orphan);
        let _ = resolve_parent_chain(&registry["m"], &registry, Some(&diagnostics));
        assert_eq!(diagnostics.warning_count(), 1);
    }
}
