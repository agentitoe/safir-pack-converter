//! BetterModels adapter: tolerant parser for hierarchical model exports.

use safir_core::analyzer::{Confidence, PluginFinding};
use safir_core::engine::{ParseOutput, ResourcePackAdapter};
use safir_core::error::{Diagnostics, Result};
use safir_core::ir::{
    AnimationIr, Bone, BoneKeyframes, BoxCube, ElementRotation, GeometryIr, Interpolation,
    KeyframeVec, LoopMode, ModelBasis, TextureIr,
};
use safir_core::pack::PackContext;
use serde_json::Value;
use std::collections::BTreeMap;

pub const ADAPTER_ID: &str = "bettermodels";

#[derive(Debug, Default)]
pub struct BetterModelsAdapter;

impl ResourcePackAdapter for BetterModelsAdapter {
    fn id(&self) -> &'static str {
        ADAPTER_ID
    }
    fn name(&self) -> &'static str {
        "BetterModels"
    }
    fn detect(&self, ctx: &PackContext) -> PluginFinding {
        let evidence: Vec<String> = ctx
            .paths()
            .into_iter()
            .filter(|p| {
                let l = p.to_ascii_lowercase();
                l.contains("bettermodel") || l.contains("bettermodels")
            })
            .take(5)
            .collect();
        PluginFinding {
            id: ADAPTER_ID.into(),
            name: self.name().into(),
            confidence: if evidence.is_empty() {
                Confidence::Low
            } else {
                Confidence::High
            },
            evidence,
        }
    }
    fn parse(&self, ctx: &PackContext) -> Result<ParseOutput> {
        let diagnostics = Diagnostics::new();
        let mut output = ParseOutput::default();
        for file in ctx.iter().filter(|f| is_model_file(&f.path)) {
            let value = match parse_value(&file.bytes, &file.path) {
                Ok(v) => v,
                Err(e) => {
                    diagnostics.warn(ADAPTER_ID, "invalid_model", format!("{}: {e}", file.path));
                    continue;
                }
            };
            parse_document(&file.path, &value, &mut output, &diagnostics);
        }
        Ok(output)
    }
}
fn is_model_file(p: &str) -> bool {
    let l = p.to_ascii_lowercase();
    (l.contains("bettermodel") || l.contains("bettermodels"))
        && (l.ends_with(".json") || l.ends_with(".yml") || l.ends_with(".yaml"))
}
fn parse_value(bytes: &[u8], path: &str) -> std::result::Result<Value, String> {
    if path.to_ascii_lowercase().ends_with(".json") {
        serde_json::from_slice(bytes).map_err(|e| e.to_string())
    } else {
        let y: serde_yaml::Value = serde_yaml::from_slice(bytes).map_err(|e| e.to_string())?;
        serde_json::to_value(y).map_err(|e| e.to_string())
    }
}
fn parse_document(path: &str, value: &Value, output: &mut ParseOutput, d: &Diagnostics) {
    let Some(root) = value.as_object() else {
        d.warn(
            ADAPTER_ID,
            "invalid_document",
            format!("{path} is not an object"),
        );
        return;
    };
    if let Some(models) = root.get("models").and_then(Value::as_array) {
        for (i, m) in models.iter().enumerate() {
            parse_one(path, &format!("model_{i}"), m, output, d)
        }
    } else {
        parse_one(path, "model", value, output, d)
    }
}
fn parse_one(path: &str, fallback: &str, value: &Value, output: &mut ParseOutput, d: &Diagnostics) {
    let Some(root) = value.as_object() else {
        return;
    };
    let id = root
        .get("id")
        .or_else(|| root.get("name"))
        .and_then(Value::as_str)
        .unwrap_or(fallback)
        .to_owned();
    let mut bones = Vec::new();
    let bones_value = root
        .get("bones")
        .or_else(|| root.get("groups"))
        .or_else(|| root.get("outliner"));
    if let Some(a) = bones_value.and_then(Value::as_array) {
        for (i, b) in a.iter().enumerate() {
            parse_bone(b, None, &format!("bone_{i}"), &mut bones, d)
        }
    } else if let Some(o) = bones_value.and_then(Value::as_object) {
        for (name, b) in o {
            parse_bone(
                b,
                b.as_object()
                    .and_then(|x| string_field(x, "parent"))
                    .as_deref(),
                name,
                &mut bones,
                d,
            )
        }
    }
    if bones.is_empty() {
        if let Some(cubes) = root
            .get("cubes")
            .or_else(|| root.get("elements"))
            .and_then(Value::as_array)
        {
            bones.push(Bone {
                name: "root".into(),
                cubes: cubes.iter().filter_map(|c| parse_cube(c, d)).collect(),
                ..Default::default()
            })
        }
    }
    if bones.is_empty() {
        d.warn(
            ADAPTER_ID,
            "no_geometry",
            format!("{path} contains no bones or cubes"),
        );
        return;
    }
    let mut textures = Vec::new();
    collect_strings(root, &["texture", "texture_path", "image"], &mut textures);
    for t in textures {
        let tex = TextureIr::from_pack(&t, &[], ADAPTER_ID);
        output.ir.textures.insert(tex.id.clone(), tex);
    }
    let geometry_id = format!("bettermodels_{id}");
    validate_hierarchy(&bones, path, d);
    output.ir.geometries.insert(
        geometry_id.clone(),
        GeometryIr {
            id: geometry_id,
            description: format!("BetterModels geometry from {path}"),
            texture_width: number(root, "texture_width").unwrap_or(64.0) as u32,
            texture_height: number(root, "texture_height").unwrap_or(64.0) as u32,
            visible_bounds: calculate_bounds(&bones),
            bones,
            basis: ModelBasis::BoneHierarchy,
            source: ADAPTER_ID.into(),
        },
    );
    if let Some(animations) = root.get("animations") {
        parse_animations(&id, animations, output, d)
    }
}
fn parse_bone(
    value: &Value,
    parent: Option<&str>,
    fallback: &str,
    bones: &mut Vec<Bone>,
    d: &Diagnostics,
) {
    let Some(o) = value.as_object() else {
        d.warn(
            ADAPTER_ID,
            "invalid_bone",
            format!("{fallback} is not an object"),
        );
        return;
    };
    let name = string_field(o, "name").unwrap_or_else(|| fallback.into());
    let cubes = o
        .get("cubes")
        .or_else(|| o.get("elements"))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|c| parse_cube(c, d)).collect())
        .unwrap_or_default();
    let pivot = vec3(o.get("pivot").or_else(|| o.get("origin"))).unwrap_or([0.; 3]);
    let rotation = vec3(o.get("rotation"));
    let translation = vec3(o.get("translation"));
    let scale = vec3(o.get("scale"));
    bones.push(Bone {
        name: name.clone(),
        parent: parent.map(str::to_owned),
        pivot,
        cubes,
        extra_rotation: rotation,
        extra_translation: translation,
        extra_scale: scale,
    });
    if let Some(children) = o
        .get("children")
        .or_else(|| o.get("bones"))
        .and_then(Value::as_array)
    {
        for (i, c) in children.iter().enumerate() {
            parse_bone(c, Some(&name), &format!("{name}_{i}"), bones, d)
        }
    }
}
fn parse_cube(value: &Value, _d: &Diagnostics) -> Option<BoxCube> {
    let o = value.as_object()?;
    let from = vec3(o.get("from").or_else(|| o.get("origin")))?;
    let to = vec3(o.get("to").or_else(|| o.get("end"))).unwrap_or([
        from[0] + 1.,
        from[1] + 1.,
        from[2] + 1.,
    ]);
    let mut face_uvs = BTreeMap::new();
    let mut face_textures = BTreeMap::new();
    if let Some(faces) = o.get("faces").and_then(Value::as_object) {
        for (face, v) in faces {
            if let Some(fo) = v.as_object() {
                if let Some(u) = quad(fo.get("uv").or_else(|| fo.get("uvs"))) {
                    face_uvs.insert(face.clone(), u);
                }
                if let Some(t) = fo
                    .get("texture")
                    .or_else(|| fo.get("texture_path"))
                    .and_then(Value::as_str)
                {
                    face_textures.insert(face.clone(), t.into());
                }
            }
        }
    }
    Some(BoxCube {
        origin: from,
        size: [to[0] - from[0], to[1] - from[1], to[2] - from[2]],
        uv: face_uvs.values().next().map(|u| [u[0], u[1]]),
        face_uvs,
        face_textures,
        rotation: o.get("rotation").and_then(parse_rotation),
        inflate: number(o, "inflate").map(|n| n as f32),
    })
}
fn parse_rotation(v: &Value) -> Option<ElementRotation> {
    let o = v.as_object()?;
    Some(ElementRotation {
        origin: vec3(o.get("origin")).unwrap_or([0.; 3]),
        axis: o.get("axis").and_then(Value::as_str).unwrap_or("y").into(),
        angle: number(o, "angle").unwrap_or(0.) as f32,
    })
}
fn parse_animations(model_id: &str, value: &Value, output: &mut ParseOutput, d: &Diagnostics) {
    let entries = value
        .as_object()
        .into_iter()
        .flat_map(|o| o.iter())
        .map(|(k, v)| (k.clone(), v));
    for (name, raw) in entries {
        let Some(o) = raw.as_object() else {
            d.warn(
                ADAPTER_ID,
                "invalid_animation",
                format!("animation {name} is not an object"),
            );
            continue;
        };
        let id = format!("animation.{model_id}.{name}");
        let length = number(o, "length")
            .or_else(|| number(o, "duration"))
            .unwrap_or(0.);
        let loop_mode = match o
            .get("loop")
            .and_then(Value::as_str)
            .unwrap_or("once")
            .to_ascii_lowercase()
            .as_str()
        {
            "true" | "loop" => LoopMode::Loop,
            "hold" => LoopMode::Hold,
            _ => LoopMode::Once,
        };
        let mut bones = BTreeMap::new();
        if let Some(tracks) = o
            .get("bones")
            .or_else(|| o.get("tracks"))
            .and_then(Value::as_object)
        {
            for (bone, track) in tracks {
                let Some(t) = track.as_object() else { continue };
                let channels = BoneKeyframes {
                    rotation: parse_track(t.get("rotation")),
                    translation: parse_track(t.get("translation").or_else(|| t.get("position"))),
                    scale: parse_track(t.get("scale")),
                };
                if !channels.is_empty() {
                    bones.insert(bone.clone(), channels);
                }
            }
        }
        output.ir.animations.insert(
            id.clone(),
            AnimationIr {
                id,
                length_seconds: length,
                loop_mode,
                bones,
                source: ADAPTER_ID.into(),
            },
        );
    }
}
fn parse_track(value: Option<&Value>) -> Option<KeyframeVec> {
    let v = value?;
    let o = v.as_object();
    let interpolation = match o
        .and_then(|x| x.get("interpolation"))
        .and_then(Value::as_str)
        .unwrap_or("linear")
        .to_ascii_lowercase()
        .as_str()
    {
        "step" => Interpolation::Step,
        "smooth" | "catmullrom" => Interpolation::Smooth,
        _ => Interpolation::Linear,
    };
    let source = o
        .and_then(|x| x.get("keyframes").or_else(|| x.get("frames")))
        .unwrap_or(v);
    let a = source.as_array()?;
    let mut frames = Vec::new();
    for frame in a {
        if let Some(f) = frame.as_object() {
            if let (Some(t), Some(value)) = (
                number(f, "time"),
                vec3(f.get("value").or_else(|| f.get("vector"))),
            ) {
                frames.push((t, value))
            }
        } else if let Some(a) = frame.as_array() {
            if a.len() >= 4 {
                if let (Some(t), Some(value)) =
                    (a[0].as_f64(), vec3(Some(&Value::Array(a[1..4].to_vec()))))
                {
                    frames.push((t, value))
                }
            }
        }
    }
    if frames.is_empty() {
        None
    } else {
        Some(KeyframeVec::new(frames, interpolation))
    }
}
fn validate_hierarchy(bones: &[Bone], path: &str, d: &Diagnostics) {
    let names = bones
        .iter()
        .map(|b| b.name.as_str())
        .collect::<std::collections::HashSet<_>>();
    for b in bones {
        if let Some(p) = &b.parent {
            if !names.contains(p.as_str()) {
                d.warn(
                    ADAPTER_ID,
                    "missing_bone_parent",
                    format!(
                        "{path}: bone '{}' references missing parent '{}'",
                        b.name, p
                    ),
                )
            }
        }
    }
}
fn calculate_bounds(bones: &[Bone]) -> [f32; 2] {
    let mut max_x: f32 = 0.;
    let mut max_y: f32 = 0.;
    for b in bones {
        for c in &b.cubes {
            max_x = max_x.max(c.origin[0].abs() + c.size[0].abs());
            max_y = max_y.max(c.origin[1].abs() + c.size[1].abs())
        }
    }
    [max_x.max(1.), max_y.max(1.)]
}
fn string_field(o: &serde_json::Map<String, Value>, k: &str) -> Option<String> {
    o.get(k).and_then(Value::as_str).map(str::to_owned)
}
fn number(o: &serde_json::Map<String, Value>, k: &str) -> Option<f64> {
    o.get(k).and_then(Value::as_f64)
}
fn vec3(v: Option<&Value>) -> Option<[f32; 3]> {
    let a = v?.as_array()?;
    if a.len() < 3 {
        return None;
    }
    Some([
        a[0].as_f64()? as f32,
        a[1].as_f64()? as f32,
        a[2].as_f64()? as f32,
    ])
}
fn quad(v: Option<&Value>) -> Option<[f32; 4]> {
    let a = v?.as_array()?;
    if a.len() < 4 {
        return None;
    }
    Some([
        a[0].as_f64()? as f32,
        a[1].as_f64()? as f32,
        a[2].as_f64()? as f32,
        a[3].as_f64()? as f32,
    ])
}
fn collect_strings(v: &serde_json::Map<String, Value>, keys: &[&str], out: &mut Vec<String>) {
    for (k, x) in v {
        if keys.iter().any(|key| k.eq_ignore_ascii_case(key)) {
            if let Some(s) = x.as_str() {
                out.push(s.into())
            }
        }
        if let Some(o) = x.as_object() {
            collect_strings(o, keys, out)
        }
    }
}
