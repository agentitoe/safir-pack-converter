//! Model nodes of the IR.
//!
//! Two representations live here on purpose (spec sections 2/9):
//!
//! * [`JavaModel`] — flat element cubes exactly as Minecraft Java resource
//!   packs define them (`elements`, `faces`, `from/to`, display transforms).
//!   Parsers for Vanilla/CraftEngine/Nexo/... produce these.
//! * [`GeometryIr`] — hierarchy of bones with pivots, like BlockBench /
//!   BetterModels produce, ready to serialize as Bedrock geometry.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::UnresolvedParent;

/// One face of one cube.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ElementFace {
    /// Reference into the model's texture map (or `"#uv"`-style ref).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub texture: Option<String>,
    /// Explicit UV override `[u0, v0, u1, v1]` within the texture size.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uv: Option<[f32; 4]>,
    /// Face rotation in 90° steps (0..=3), as used by Java.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub rotation: u8,
    /// Culling reference (`#down` etc.), informational.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cullface: Option<String>,
}

fn is_zero_u8(v: &u8) -> bool {
    *v == 0
}

/// A cuboid element of a Java model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct JavaElement {
    /// Lower corner `[x, y, z]` in model space (0..16).
    pub from: [f32; 3],
    /// Upper corner.
    pub to: [f32; 3],
    /// Faces of the cube; missing faces mean "not rendered".
    #[serde(default)]
    pub faces: BTreeMap<String, ElementFace>,
    /// Optional per-element rotation (single axis in Java).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotation: Option<ElementRotation>,
    /// Shade flag (informational).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shade: bool,
}

/// Single-axis rotation of an element, as Java allows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ElementRotation {
    /// Rotation origin `[x, y, z]`.
    pub origin: [f32; 3],
    /// Axis (`x`, `y` or `z`).
    pub axis: String,
    /// Angle in degrees (-45..45 in Java).
    pub angle: f32,
}

/// Display transforms (`display.thirdperson_righthand` etc.) from Java models.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct DisplayTransform {
    /// Translation `[x, y, z]` in Java's odd display space.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub translation: Vec<f32>,
    /// Rotation `[x, y, z]` degrees.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rotation: Vec<f32>,
    /// Scale `[x, y, z]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scale: Vec<f32>,
}

/// Java-format model (flat cube list).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct JavaModel {
    /// Model id (`minecraft:item/ruby_generator`).
    pub id: String,
    /// Parent model id, unresolved lazily via [`crate::ir::resolve_parent_chain`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// Parent markers preserved verbatim, e.g. `builtin/generated`.
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub unresolved_parents: Vec<UnresolvedParent>,
    /// Texture alias table of this model (`particle`, `layer0`, ...).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub textures: BTreeMap<String, String>,
    /// Cube elements, when this model defines geometry itself.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<JavaElement>,
    /// Display transforms.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub display: BTreeMap<String, DisplayTransform>,
    /// Origin marker.
    #[serde(default)]
    pub source: String,
}

impl JavaModel {
    /// Mark a parent as knowingly unresolvable without warning later.
    pub fn add_unresolved(&mut self, id: impl Into<String>) {
        self.unresolved_parents
            .push(UnresolvedParent { id: id.into() });
    }
}

/// Which coordinate basis a geometry was authored in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ModelBasis {
    /// Plain Java resource-pack model (flat cubes, 0..16 space).
    #[default]
    JavaFlatModel,
    /// BlockBench-style bone hierarchy (BetterModels, ModelEngine).
    BoneHierarchy,
}

/// One cubic box attached to a bone (Bedrock `cubes` entry semantics).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct BoxCube {
    /// Corner position in Bedrock block units relative to the entity origin.
    pub origin: [f32; 3],
    /// Size `[sx, sy, sz]`.
    pub size: [f32; 3],
    /// UV origin `[u, v]` into the bound texture.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uv: Option<[f32; 2]>,
    /// Complete per-face UV rectangles in Java face order.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub face_uvs: BTreeMap<String, [f32; 4]>,
    /// Java element rotation axis, angle and converted pivot metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<ElementRotation>,
    /// Face texture references after resolving `#alias` values.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub face_textures: BTreeMap<String, String>,
    /// Inflate amount (Java equivalent `-inflate` / Grow).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inflate: Option<f32>,
}

/// Hierarchical bone in a [`GeometryIr`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Bone {
    /// Bone name, unique within the geometry.
    pub name: String,
    /// Parent bone name, absent for roots.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// Pivot point in Bedrock coordinates.
    pub pivot: [f32; 3],
    /// Cubes bound to this bone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cubes: Vec<BoxCube>,
    /// Initial per-bone transform overrides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_rotation: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_translation: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_scale: Option<[f32; 3]>,
}

/// Rebuilt hierarchical geometry ready to become Bedrock `geometry.<id>`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct GeometryIr {
    /// Geometry id (`geometry.safir.ruby`).
    pub id: String,
    /// Human readable description.
    #[serde(default)]
    pub description: String,
    /// Width of the texture this geometry is UV-mapped against.
    pub texture_width: u32,
    /// Height of that texture.
    pub texture_height: u32,
    /// Visible bounds computed from bones/cubes; `(width, height)`.
    pub visible_bounds: [f32; 2],
    /// Bones with their hierarchy.
    pub bones: Vec<Bone>,
    /// Basis the data came from.
    pub basis: ModelBasis,
    /// Origin marker.
    #[serde(default)]
    pub source: String,
}
