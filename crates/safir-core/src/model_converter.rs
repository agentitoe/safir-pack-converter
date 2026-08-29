//! Generic Java model → Bedrock geometry conversion.

use crate::error::Diagnostics;
use crate::ir::model::{Bone, BoxCube, GeometryIr, JavaElement, JavaModel};
use crate::ir::{AssetId, SafirIr, resolve_parent_chain};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

/// Features available in a parsed Java model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ModelCapabilities {
    /// At least one element is available.
    pub elements: bool,
    /// At least one element has a rotation.
    pub element_rotations: bool,
    /// A display transform is present.
    pub display_transforms: bool,
    /// At least one face has explicit UV coordinates.
    pub face_uvs: bool,
    /// The direct parent reference resolves in the registry.
    pub parent_chain: bool,
}

/// Converts all element-bearing Java models into geometry IR.
#[must_use]
pub fn convert_models(ir: &mut SafirIr, diagnostics: &Diagnostics) -> usize {
    let ids: Vec<AssetId> = ir.java_models.keys().cloned().collect();
    let mut converted = 0;
    for id in ids {
        let Some(model) = ir.java_models.get(&id) else {
            continue;
        };
        let root = resolve_parent_chain(model, &ir.java_models, Some(diagnostics));
        if root.elements.is_empty() {
            continue;
        }
        let cubes: Vec<BoxCube> = root
            .elements
            .iter()
            .map(|e| element_to_cube(e, &root.textures))
            .collect();
        let bounds = visible_bounds(&cubes);
        ir.geometries.insert(
            format!("safir_{id}"),
            GeometryIr {
                id: id.replace(['/', ':'], "_"),
                description: format!("Safir geometry rebuilt from {id}"),
                texture_width: 64,
                texture_height: 64,
                visible_bounds: bounds,
                bones: vec![Bone {
                    name: "root".into(),
                    parent: None,
                    pivot: [0.0; 3],
                    cubes,
                    extra_rotation: None,
                    extra_translation: None,
                    extra_scale: None,
                }],
                basis: crate::ir::ModelBasis::JavaFlatModel,
                source: model.source.clone(),
            },
        );
        converted += 1;
    }
    converted
}

/// Returns capabilities without making assumptions about a plugin format.
#[must_use]
pub fn capabilities(
    model: &JavaModel,
    registry: &IndexMap<AssetId, JavaModel>,
) -> ModelCapabilities {
    let effective = resolve_parent_chain(model, registry, None);
    ModelCapabilities {
        elements: !effective.elements.is_empty(),
        element_rotations: effective.elements.iter().any(|e| e.rotation.is_some()),
        display_transforms: !model.display.is_empty(),
        face_uvs: effective
            .elements
            .iter()
            .flat_map(|e| e.faces.values())
            .any(|f| f.uv.is_some()),
        parent_chain: model
            .parent
            .as_ref()
            .is_some_and(|p| registry.contains_key(p)),
    }
}

fn element_to_cube(
    element: &JavaElement,
    textures: &std::collections::BTreeMap<String, String>,
) -> BoxCube {
    let size = [
        (element.to[0] - element.from[0]).abs(),
        (element.to[1] - element.from[1]).abs(),
        (element.to[2] - element.from[2]).abs(),
    ];
    let mut origin = [-element.to[0], element.from[1], -element.to[2]];
    let mut inflate = None;
    if let Some(rotation) = &element.rotation {
        let pivot = java_to_bedrock(rotation.origin);
        origin = [
            origin[0].min(pivot[0]),
            origin[1].min(pivot[1]),
            origin[2].min(pivot[2]),
        ];
        // Bedrock cube IR retains the original rotation; this conservative
        // inflate prevents the generated bounds from clipping the cube.
        inflate = Some(rotation.angle.to_radians().sin().abs() * size[0].max(size[2]) * 0.5);
    }
    let face_uvs = element
        .faces
        .iter()
        .filter_map(|(name, face)| face.uv.map(|uv| (name.clone(), uv)))
        .collect::<std::collections::BTreeMap<_, _>>();
    let face_textures = element
        .faces
        .iter()
        .filter_map(|(name, face)| {
            face.texture
                .as_ref()
                .map(|texture| (name.clone(), resolve_alias(texture, textures)))
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    let uv = face_uvs.values().next().map(|uv| [uv[0], uv[1]]);
    BoxCube {
        origin,
        size,
        uv,
        face_uvs,
        face_textures,
        rotation: element.rotation.clone(),
        inflate,
    }
}

fn resolve_alias(reference: &str, textures: &std::collections::BTreeMap<String, String>) -> String {
    let mut current = reference.to_string();
    for _ in 0..32 {
        let Some(alias) = current.strip_prefix('#') else {
            break;
        };
        let Some(next) = textures.get(alias) else {
            break;
        };
        if next == &current {
            break;
        }
        current = next.clone();
    }
    current
}

fn java_to_bedrock(point: [f32; 3]) -> [f32; 3] {
    [-point[0], point[1], -point[2]]
}

fn visible_bounds(cubes: &[BoxCube]) -> [f32; 2] {
    if cubes.is_empty() {
        return [1.0, 1.0];
    }
    let min_y = cubes
        .iter()
        .map(|c| c.origin[1] - c.inflate.unwrap_or(0.0))
        .fold(f32::INFINITY, f32::min);
    let max_y = cubes
        .iter()
        .map(|c| c.origin[1] + c.size[1] + c.inflate.unwrap_or(0.0))
        .fold(f32::NEG_INFINITY, f32::max);
    let min_x = cubes
        .iter()
        .map(|c| c.origin[0] - c.inflate.unwrap_or(0.0))
        .fold(f32::INFINITY, f32::min);
    let max_x = cubes
        .iter()
        .map(|c| c.origin[0] + c.size[0] + c.inflate.unwrap_or(0.0))
        .fold(f32::NEG_INFINITY, f32::max);
    [(max_x - min_x).max(1.0), (max_y - min_y).max(1.0)]
}

/// Resolve model texture aliases through the parent chain.
#[must_use]
pub fn effective_textures(
    model: &JavaModel,
    registry: &IndexMap<AssetId, JavaModel>,
) -> IndexMap<String, String> {
    let mut chain = Vec::new();
    let mut current = model;
    for _ in 0..32 {
        chain.push(current);
        let Some(parent) = current.parent.as_ref() else {
            break;
        };
        let Some(next) = registry.get(parent) else {
            break;
        };
        current = next;
    }
    let mut textures = IndexMap::new();
    for (key, value) in chain.into_iter().rev().flat_map(|m| m.textures.iter()) {
        textures.insert(key.clone(), value.clone());
    }
    textures
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::model::{ElementFace, ElementRotation, JavaElement};
    use std::collections::BTreeMap;

    fn element() -> JavaElement {
        JavaElement {
            from: [1.0, 2.0, 3.0],
            to: [5.0, 6.0, 7.0],
            faces: BTreeMap::from([
                (
                    "north".into(),
                    ElementFace {
                        texture: Some("#layer0".into()),
                        uv: Some([2.0, 3.0, 6.0, 7.0]),
                        ..Default::default()
                    },
                ),
                (
                    "up".into(),
                    ElementFace {
                        uv: Some([1.0, 2.0, 5.0, 6.0]),
                        ..Default::default()
                    },
                ),
            ]),
            ..Default::default()
        }
    }

    #[test]
    fn converts_java_coordinates_and_all_face_uvs() {
        let cube = element_to_cube(
            &element(),
            &BTreeMap::from([("layer0".into(), "minecraft:item/ruby".into())]),
        );
        assert_eq!(cube.origin, [-5.0, 2.0, -7.0]);
        assert_eq!(cube.size, [4.0, 4.0, 4.0]);
        assert_eq!(cube.uv, Some([2.0, 3.0]));
        assert_eq!(cube.face_uvs.len(), 2);
        assert_eq!(cube.face_textures["north"], "minecraft:item/ruby");
    }

    #[test]
    fn rotation_increases_conservative_bounds() {
        let mut value = element();
        value.rotation = Some(ElementRotation {
            origin: [2.0, 2.0, 2.0],
            axis: "y".into(),
            angle: 22.5,
        });
        let cube = element_to_cube(&value, &BTreeMap::new());
        assert!(cube.inflate.unwrap_or_default() > 0.0);
        assert!(visible_bounds(&[cube])[1] > 4.0);
    }

    #[test]
    fn effective_textures_child_overrides_parent() {
        let parent = JavaModel {
            id: "base".into(),
            textures: BTreeMap::from([("layer0".into(), "base".into())]),
            ..Default::default()
        };
        let child = JavaModel {
            id: "child".into(),
            parent: Some("base".into()),
            textures: BTreeMap::from([("layer0".into(), "child".into())]),
            ..Default::default()
        };
        let registry = IndexMap::from([("base".into(), parent), ("child".into(), child.clone())]);
        assert_eq!(effective_textures(&child, &registry)["layer0"], "child");
    }
}
