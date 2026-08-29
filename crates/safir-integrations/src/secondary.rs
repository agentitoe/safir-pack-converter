//! Tolerant adapters for secondary plugin resource layouts.
//!
//! These plugins have changed their on-disk schema several times. The adapters
//! therefore use small, case-insensitive field probes instead of binding to a
//! single version. Unknown definitions are retained in `unknown_resources`.

use std::collections::BTreeMap;

use safir_core::analyzer::{Confidence, PluginFinding};
use safir_core::engine::{ParseOutput, ResourcePackAdapter};
use safir_core::error::{Diagnostics, Result};
use safir_core::ir::{
    AnimationIr, Bone, BoneKeyframes, BoxCube, GeometryIr, Interpolation, ItemIr, ItemOverride,
    JavaElement, JavaModel, KeyframeVec, LoopMode, ModelBasis, SoundIr, TextureIr,
    UnknownResourceIr,
};
use safir_core::pack::PackContext;
use serde_json::{Map, Value};

/// Shared implementation used by each secondary integration.
#[derive(Debug, Clone, Copy)]
pub struct SecondaryAdapter {
    pub id: &'static str,
    pub name: &'static str,
    pub markers: &'static [&'static str],
}

impl ResourcePackAdapter for SecondaryAdapter {
    fn id(&self) -> &'static str {
        self.id
    }

    fn name(&self) -> &'static str {
        self.name
    }

    fn detect(&self, ctx: &PackContext) -> PluginFinding {
        let evidence = ctx
            .paths()
            .into_iter()
            .filter(|path| self.matches(path))
            .take(5)
            .collect::<Vec<_>>();
        PluginFinding {
            id: self.id.into(),
            name: self.name.into(),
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
        for file in ctx
            .iter()
            .filter(|file| is_config(&file.path) && self.matches(&file.path))
        {
            let value = match parse_value(&file.bytes, &file.path) {
                Ok(value) => value,
                Err(error) => {
                    diagnostics.warn(
                        self.id,
                        "invalid_definition",
                        format!("{}: {error}", file.path),
                    );
                    continue;
                }
            };
            walk(*self, &file.path, None, &value, &mut output, &diagnostics);
        }
        Ok(output)
    }
}

impl SecondaryAdapter {
    fn matches(&self, path: &str) -> bool {
        let lower = path.to_ascii_lowercase();
        self.markers
            .iter()
            .any(|marker| lower.contains(&marker.to_ascii_lowercase()))
    }
}

/// Markers intentionally remain plugin-specific so two installed integrations
/// cannot parse the same generic `contents/items` directory.
pub const NEXO: SecondaryAdapter = SecondaryAdapter {
    id: "nexo",
    name: "Nexo",
    markers: &["nexo", "plugins/nexo"],
};
pub const ITEMSADDER: SecondaryAdapter = SecondaryAdapter {
    id: "itemsadder",
    name: "ItemsAdder",
    markers: &["itemsadder", "plugins/itemsadder"],
};
pub const ORAXEN: SecondaryAdapter = SecondaryAdapter {
    id: "oraxen",
    name: "Oraxen",
    markers: &["oraxen", "plugins/oraxen"],
};
pub const ECOITEMS: SecondaryAdapter = SecondaryAdapter {
    id: "ecoitems",
    name: "EcoItems",
    markers: &["ecoitems", "eco/items"],
};
pub const MODELENGINE: SecondaryAdapter = SecondaryAdapter {
    id: "modelengine",
    name: "ModelEngine",
    markers: &["modelengine", "models/entity-engine", "pre-made-models"],
};

fn is_config(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".json") || lower.ends_with(".yml") || lower.ends_with(".yaml")
}

fn parse_value(bytes: &[u8], path: &str) -> std::result::Result<Value, String> {
    if path.to_ascii_lowercase().ends_with(".json") {
        serde_json::from_slice(bytes).map_err(|e| e.to_string())
    } else {
        let yaml: serde_yaml::Value = serde_yaml::from_slice(bytes).map_err(|e| e.to_string())?;
        serde_json::to_value(yaml).map_err(|e| e.to_string())
    }
}

fn walk(
    adapter: SecondaryAdapter,
    path: &str,
    suggested_id: Option<&str>,
    value: &Value,
    output: &mut ParseOutput,
    diagnostics: &Diagnostics,
) {
    match value {
        Value::Object(object) => {
            let id = find_string(object, &["id", "name", "key"])
                .or_else(|| suggested_id.map(str::to_owned));
            if let Some(id) = id.as_deref() {
                if looks_like_resource(object) {
                    parse_resource(adapter, path, id, object, output, diagnostics);
                }
            }
            for (key, child) in object {
                let child_id = child.as_object().and_then(|child_object| {
                    if is_resource_key(key) || looks_like_resource(child_object) {
                        Some(key.as_str())
                    } else {
                        None
                    }
                });
                walk(
                    adapter,
                    &format!("{path}#{key}"),
                    child_id,
                    child,
                    output,
                    diagnostics,
                );
            }
        }
        Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                walk(
                    adapter,
                    &format!("{path}[{index}]"),
                    None,
                    child,
                    output,
                    diagnostics,
                );
            }
        }
        _ => {}
    }
}

fn is_resource_key(key: &str) -> bool {
    matches!(
        key.to_ascii_lowercase().as_str(),
        "item"
            | "items"
            | "block"
            | "blocks"
            | "model"
            | "models"
            | "furniture"
            | "animation"
            | "animations"
            | "sound"
            | "sounds"
    )
}

fn looks_like_resource(object: &Map<String, Value>) -> bool {
    [
        "id",
        "name",
        "key",
        "type",
        "kind",
        "item",
        "material",
        "base_item",
        "model",
        "geometry",
        "texture",
        "icon",
        "image",
        "sound",
        "sounds",
        "animation",
        "animations",
        "bones",
        "elements",
        "cubes",
    ]
    .iter()
    .any(|key| object.contains_key(*key))
}

fn logical_id(adapter: SecondaryAdapter, raw: &str) -> String {
    if raw.contains(':') {
        raw.to_owned()
    } else {
        format!("{}:{raw}", adapter.id)
    }
}

fn parse_resource(
    adapter: SecondaryAdapter,
    path: &str,
    raw_id: &str,
    object: &Map<String, Value>,
    output: &mut ParseOutput,
    diagnostics: &Diagnostics,
) {
    let id = logical_id(adapter, raw_id);
    let kind = find_string(object, &["type", "kind", "category"])
        .unwrap_or_default()
        .to_ascii_lowercase();

    // Item detection is deliberately before model detection: plugin item
    // definitions commonly contain both `material` and a nested `model`.
    if kind.contains("item")
        || object.contains_key("item")
        || object.contains_key("material")
        || object.contains_key("base_item")
    {
        let model_id = model_reference(adapter, object, &id);
        output.ir.items.insert(
            id.clone(),
            ItemIr {
                id: id.clone(),
                base_vanilla_item: find_string(object, &["item", "material", "base_item"])
                    .unwrap_or_else(|| "minecraft:paper".into()),
                model_id: model_id.clone(),
                overrides: parse_overrides(adapter, object),
                source: adapter.id.into(),
            },
        );
        if let Some(model) = object.get("model").and_then(Value::as_object) {
            parse_model(adapter, &id, model, output, diagnostics);
        }
    }

    if kind.contains("model") || kind.contains("geometry") {
        parse_model(adapter, &id, object, output, diagnostics);
    }

    if let Some(model_value) = object
        .get("model")
        .or_else(|| object.get("geometry"))
        .or_else(|| object.get("model_data"))
    {
        match model_value {
            Value::String(model_id) => {
                let model_id = logical_id(adapter, model_id);
                output
                    .ir
                    .java_models
                    .entry(model_id.clone())
                    .or_insert_with(|| JavaModel {
                        id: model_id,
                        parent: find_string(object, &["parent"]),
                        source: adapter.id.into(),
                        ..Default::default()
                    });
            }
            Value::Object(model) => parse_model(adapter, &id, model, output, diagnostics),
            _ => diagnostics.warn(
                adapter.id,
                "invalid_model_reference",
                format!("{path} has a non-string/non-object model reference"),
            ),
        }
    }

    if kind.contains("sound") || object.contains_key("sound") || object.contains_key("sounds") {
        if let Some(sound) = sound_from_object(&id, object) {
            output.ir.sounds.insert(sound.id.clone(), sound);
        }
    }

    if kind.contains("animation")
        || object.contains_key("animation")
        || object.contains_key("animations")
    {
        parse_animations(adapter, &id, object, output, diagnostics);
    }

    collect_textures(adapter, object, output);

    if !has_known_kind(object) {
        output.ir.unknown_resources.insert(
            id.clone(),
            UnknownResourceIr {
                id,
                path: path.into(),
                source: adapter.id.into(),
                value: Value::Object(object.clone()),
            },
        );
    }
}

fn has_known_kind(object: &Map<String, Value>) -> bool {
    [
        "item",
        "material",
        "base_item",
        "model",
        "geometry",
        "texture",
        "icon",
        "image",
        "sound",
        "sounds",
        "animation",
        "animations",
        "bones",
        "elements",
        "cubes",
    ]
    .iter()
    .any(|key| object.contains_key(*key))
}

fn model_reference(
    adapter: SecondaryAdapter,
    object: &Map<String, Value>,
    fallback: &str,
) -> Option<String> {
    let value = object
        .get("model")
        .or_else(|| object.get("geometry"))
        .or_else(|| object.get("model_data"))?;
    Some(match value {
        Value::String(id) => logical_id(adapter, id),
        Value::Object(model) => logical_id(
            adapter,
            &find_string(model, &["id", "name", "key"]).unwrap_or_else(|| fallback.into()),
        ),
        _ => fallback.to_owned(),
    })
}

fn parse_model(
    adapter: SecondaryAdapter,
    fallback_id: &str,
    model: &Map<String, Value>,
    output: &mut ParseOutput,
    diagnostics: &Diagnostics,
) {
    let model_id = find_string(model, &["id", "name", "key"])
        .map(|id| logical_id(adapter, &id))
        .unwrap_or_else(|| fallback_id.to_owned());
    let mut java = JavaModel {
        id: model_id.clone(),
        parent: find_string(model, &["parent"]),
        source: adapter.id.into(),
        ..Default::default()
    };
    if let Some(textures) = model.get("textures").and_then(Value::as_object) {
        for (key, value) in textures {
            if let Some(value) = value.as_str() {
                java.textures.insert(key.clone(), value.into());
            }
        }
    }
    if let Some(elements) = model
        .get("elements")
        .or_else(|| model.get("cubes"))
        .and_then(Value::as_array)
    {
        java.elements = elements
            .iter()
            .filter_map(|element| parse_java_element(element, diagnostics))
            .collect();
    }
    let texture_paths = model
        .get("textures")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|textures| textures.values())
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect::<Vec<_>>();
    output.ir.java_models.insert(model_id.clone(), java);
    for path in texture_paths {
        let texture = TextureIr::from_pack(&path, &[], adapter.id);
        output.ir.textures.insert(texture.id.clone(), texture);
    }

    if has_geometry_fields(model) {
        let geometry_id = format!("{}_geometry", model_id.replace(':', "_"));
        let bones = parse_bones(model, diagnostics);
        if !bones.is_empty() {
            output.ir.geometries.insert(
                geometry_id.clone(),
                GeometryIr {
                    id: geometry_id,
                    description: format!("{} geometry from {}", adapter.name, model_id),
                    texture_width: number(model, "texture_width").unwrap_or(64.0) as u32,
                    texture_height: number(model, "texture_height").unwrap_or(64.0) as u32,
                    visible_bounds: bounds(&bones),
                    bones,
                    basis: ModelBasis::BoneHierarchy,
                    source: adapter.id.into(),
                },
            );
        }
    }
}

fn parse_overrides(adapter: SecondaryAdapter, object: &Map<String, Value>) -> Vec<ItemOverride> {
    object
        .get("overrides")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let entry = entry.as_object()?;
            let model_id = find_string(entry, &["model", "model_id", "geometry"])?;
            let predicate = entry.get("predicate").and_then(Value::as_object);
            let (predicate_name, value) = predicate
                .and_then(|predicate| {
                    predicate.iter().next().and_then(|(name, value)| {
                        Some((
                            name.clone(),
                            value
                                .as_f64()
                                .or_else(|| value.as_i64().map(|n| n as f64))?,
                        ))
                    })
                })
                .or_else(|| {
                    let value = entry.get("custom_model_data").and_then(|value| {
                        value.as_f64().or_else(|| value.as_i64().map(|n| n as f64))
                    })?;
                    Some(("custom_model_data".into(), value))
                })?;
            Some(ItemOverride {
                predicate: predicate_name,
                value,
                model_id: logical_id(adapter, &model_id),
            })
        })
        .collect()
}

fn has_geometry_fields(model: &Map<String, Value>) -> bool {
    model.contains_key("bones")
        || model.contains_key("groups")
        || model.contains_key("outliner")
        || model.contains_key("cubes")
}

fn parse_bones(model: &Map<String, Value>, diagnostics: &Diagnostics) -> Vec<Bone> {
    let source = model
        .get("bones")
        .or_else(|| model.get("groups"))
        .or_else(|| model.get("outliner"));
    if let Some(array) = source.and_then(Value::as_array) {
        return array
            .iter()
            .enumerate()
            .filter_map(|(index, value)| {
                parse_bone(value, None, &format!("bone_{index}"), diagnostics)
            })
            .collect();
    }
    if let Some(object) = source.and_then(Value::as_object) {
        return object
            .iter()
            .filter_map(|(name, value)| parse_bone(value, None, name, diagnostics))
            .collect();
    }
    if let Some(cubes) = model
        .get("cubes")
        .or_else(|| model.get("elements"))
        .and_then(Value::as_array)
    {
        return vec![Bone {
            name: "root".into(),
            cubes: cubes
                .iter()
                .filter_map(|cube| parse_cube(cube, diagnostics))
                .collect(),
            ..Default::default()
        }];
    }
    Vec::new()
}

fn parse_bone(
    value: &Value,
    parent: Option<&str>,
    fallback: &str,
    diagnostics: &Diagnostics,
) -> Option<Bone> {
    let object = value.as_object()?;
    let name = find_string(object, &["name", "id"]).unwrap_or_else(|| fallback.into());
    let mut bone = Bone {
        name: name.clone(),
        parent: find_string(object, &["parent"]).or_else(|| parent.map(str::to_owned)),
        pivot: vec3(object.get("pivot").or_else(|| object.get("origin"))).unwrap_or([0.0; 3]),
        cubes: object
            .get("cubes")
            .or_else(|| object.get("elements"))
            .and_then(Value::as_array)
            .map(|cubes| {
                cubes
                    .iter()
                    .filter_map(|cube| parse_cube(cube, diagnostics))
                    .collect()
            })
            .unwrap_or_default(),
        extra_rotation: vec3(object.get("rotation")),
        extra_translation: vec3(object.get("translation")),
        extra_scale: vec3(object.get("scale")),
    };
    if let Some(children) = object
        .get("children")
        .or_else(|| object.get("bones"))
        .and_then(Value::as_array)
    {
        // The common IR is flat, so children are appended by the caller's
        // recursive helper while retaining their parent names.
        for (index, child) in children.iter().enumerate() {
            if let Some(child_bone) =
                parse_bone(child, Some(&name), &format!("{name}_{index}"), diagnostics)
            {
                bone.cubes.extend(child_bone.cubes);
            }
        }
    }
    Some(bone)
}

fn parse_cube(value: &Value, _diagnostics: &Diagnostics) -> Option<BoxCube> {
    let object = value.as_object()?;
    let from = vec3(object.get("from").or_else(|| object.get("origin")))?;
    let to = vec3(object.get("to").or_else(|| object.get("end"))).unwrap_or([
        from[0] + 1.0,
        from[1] + 1.0,
        from[2] + 1.0,
    ]);
    Some(BoxCube {
        origin: from,
        size: [to[0] - from[0], to[1] - from[1], to[2] - from[2]],
        uv: object.get("uv").and_then(quad).map(|uv| [uv[0], uv[1]]),
        face_uvs: object
            .get("faces")
            .and_then(Value::as_object)
            .map(|faces| {
                faces
                    .iter()
                    .filter_map(|(face, value)| Some((face.clone(), quad(value.get("uv")?)?)))
                    .collect()
            })
            .unwrap_or_default(),
        rotation: None,
        face_textures: BTreeMap::new(),
        inflate: number(object, "inflate").map(|value| value as f32),
    })
}

fn parse_java_element(value: &Value, _diagnostics: &Diagnostics) -> Option<JavaElement> {
    let object = value.as_object()?;
    Some(JavaElement {
        from: vec3(object.get("from"))?,
        to: vec3(object.get("to"))?,
        ..Default::default()
    })
}

fn sound_from_object(id: &str, object: &Map<String, Value>) -> Option<SoundIr> {
    let mut files = Vec::new();
    if let Some(value) = object.get("sound").or_else(|| object.get("file")) {
        collect_strings(value, &mut files);
    }
    if let Some(value) = object.get("sounds") {
        collect_strings(value, &mut files);
    }
    files.sort();
    files.dedup();
    Some(SoundIr {
        id: id.into(),
        files,
        stream: object.get("stream").and_then(Value::as_bool),
        category: find_string(object, &["category"]),
        source: id.split(':').next().unwrap_or("secondary").into(),
    })
}

fn parse_animations(
    adapter: SecondaryAdapter,
    fallback_id: &str,
    object: &Map<String, Value>,
    output: &mut ParseOutput,
    diagnostics: &Diagnostics,
) {
    let source = object
        .get("animations")
        .or_else(|| object.get("animation"))
        .unwrap_or(&Value::Null);
    let entries = match source {
        Value::Object(entries) if looks_like_animation(entries) => vec![("default".into(), source)],
        Value::Object(entries) => entries
            .iter()
            .map(|(id, value)| (id.clone(), value))
            .collect(),
        _ => Vec::new(),
    };
    for (name, value) in entries {
        let Some(animation) = value.as_object() else {
            diagnostics.warn(
                adapter.id,
                "invalid_animation",
                format!("{fallback_id}:{name} is not an object"),
            );
            continue;
        };
        let id = format!("animation.{}.{}", fallback_id.replace(':', "_"), name);
        let length = number(animation, "length")
            .or_else(|| number(animation, "duration"))
            .unwrap_or_default();
        let loop_mode = match animation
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
        if let Some(tracks) = animation
            .get("bones")
            .or_else(|| animation.get("tracks"))
            .and_then(Value::as_object)
        {
            for (bone, track) in tracks {
                let Some(track) = track.as_object() else {
                    continue;
                };
                let channels = BoneKeyframes {
                    rotation: parse_track(track.get("rotation")),
                    translation: parse_track(
                        track.get("translation").or_else(|| track.get("position")),
                    ),
                    scale: parse_track(track.get("scale")),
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
                source: adapter.id.into(),
            },
        );
    }
}

fn looks_like_animation(object: &Map<String, Value>) -> bool {
    object.contains_key("length")
        || object.contains_key("duration")
        || object.contains_key("bones")
        || object.contains_key("tracks")
}

fn parse_track(value: Option<&Value>) -> Option<KeyframeVec> {
    let value = value?;
    let object = value.as_object();
    let interpolation = match object
        .and_then(|object| object.get("interpolation"))
        .and_then(Value::as_str)
        .unwrap_or("linear")
        .to_ascii_lowercase()
        .as_str()
    {
        "step" => Interpolation::Step,
        "smooth" | "catmullrom" => Interpolation::Smooth,
        _ => Interpolation::Linear,
    };
    let frames = object
        .and_then(|object| object.get("keyframes").or_else(|| object.get("frames")))
        .unwrap_or(value)
        .as_array()?;
    let parsed = frames
        .iter()
        .filter_map(|frame| {
            let frame = frame.as_object()?;
            Some((
                number(frame, "time")?,
                vec3(frame.get("value").or_else(|| frame.get("vector")))?,
            ))
        })
        .collect::<Vec<_>>();
    (!parsed.is_empty()).then(|| KeyframeVec::new(parsed, interpolation))
}

fn collect_textures(
    adapter: SecondaryAdapter,
    object: &Map<String, Value>,
    output: &mut ParseOutput,
) {
    for (key, value) in object {
        if matches!(
            key.to_ascii_lowercase().as_str(),
            "texture" | "icon" | "image"
        ) {
            if let Some(path) = value.as_str() {
                let texture = TextureIr::from_pack(path, &[], adapter.id);
                output.ir.textures.insert(texture.id.clone(), texture);
            }
        }
        if let Some(nested) = value.as_object() {
            collect_textures(adapter, nested, output);
        }
    }
}

fn collect_strings(value: &Value, output: &mut Vec<String>) {
    match value {
        Value::String(value) => output.push(value.clone()),
        Value::Array(values) => values
            .iter()
            .for_each(|value| collect_strings(value, output)),
        Value::Object(object) => object
            .values()
            .for_each(|value| collect_strings(value, output)),
        _ => {}
    }
}

fn find_string(object: &Map<String, Value>, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| object.get(*key).and_then(Value::as_str).map(str::to_owned))
}

fn number(object: &Map<String, Value>, key: &str) -> Option<f64> {
    object
        .get(key)
        .and_then(|value| value.as_f64().or_else(|| value.as_i64().map(|n| n as f64)))
}

fn vec3(value: Option<&Value>) -> Option<[f32; 3]> {
    let values = value?.as_array()?;
    if values.len() < 3 {
        return None;
    }
    Some([
        values[0].as_f64()? as f32,
        values[1].as_f64()? as f32,
        values[2].as_f64()? as f32,
    ])
}

fn quad(value: &Value) -> Option<[f32; 4]> {
    let values = value.as_array()?;
    if values.len() < 4 {
        return None;
    }
    Some([
        values[0].as_f64()? as f32,
        values[1].as_f64()? as f32,
        values[2].as_f64()? as f32,
        values[3].as_f64()? as f32,
    ])
}

fn bounds(bones: &[Bone]) -> [f32; 2] {
    let mut x: f32 = 1.0;
    let mut y: f32 = 1.0;
    for bone in bones {
        for cube in &bone.cubes {
            x = x.max(cube.origin[0].abs() + cube.size[0].abs());
            y = y.max(cube.origin[1].abs() + cube.size[1].abs());
        }
    }
    [x, y]
}
