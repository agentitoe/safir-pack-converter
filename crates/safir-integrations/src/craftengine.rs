//! Tolerant CraftEngine adapter.
//! CraftEngine resource layouts vary by version; this adapter deliberately
//! normalizes recognizable fields and preserves the original value otherwise.

use safir_core::analyzer::{Confidence, PluginFinding};
use safir_core::engine::{ParseOutput, ResourcePackAdapter};
use safir_core::error::{Diagnostics, Result};
use safir_core::ir::{
    BlockIr, FurnitureIr, GlyphDefinition, GlyphFont, GlyphTexture, ItemIr, JavaModel, SoundIr,
    TextureIr, UnknownResourceIr,
};
use safir_core::pack::PackContext;
use serde_json::{Map, Value};

pub const ADAPTER_ID: &str = "craftengine";

#[derive(Debug, Default)]
pub struct CraftEngineAdapter;

impl ResourcePackAdapter for CraftEngineAdapter {
    fn id(&self) -> &'static str {
        ADAPTER_ID
    }
    fn name(&self) -> &'static str {
        "CraftEngine"
    }

    fn detect(&self, ctx: &PackContext) -> PluginFinding {
        let evidence: Vec<String> = ctx
            .paths()
            .into_iter()
            .filter(|p| {
                let lower = p.to_ascii_lowercase();
                lower.starts_with("contents/")
                    || lower.contains("/contents/")
                    || lower.contains("craftengine")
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
        for file in ctx.iter().filter(|f| is_definition(&f.path)) {
            let value = match parse_value(&file.bytes, &file.path) {
                Ok(v) => v,
                Err(e) => {
                    diagnostics.warn(
                        ADAPTER_ID,
                        "invalid_resource_definition",
                        format!("{}: {e}", file.path),
                    );
                    continue;
                }
            };
            let namespace = namespace_from_path(&file.path);
            walk_definition(&file.path, &namespace, &value, &mut output, &diagnostics);
        }
        Ok(output)
    }
}

fn is_definition(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    (lower.ends_with(".yml") || lower.ends_with(".yaml") || lower.ends_with(".json"))
        && !lower.ends_with("pack.mcmeta")
}

fn parse_value(bytes: &[u8], path: &str) -> std::result::Result<Value, String> {
    if path.to_ascii_lowercase().ends_with(".json") {
        serde_json::from_slice(bytes).map_err(|e| e.to_string())
    } else {
        let yaml: serde_yaml::Value = serde_yaml::from_slice(bytes).map_err(|e| e.to_string())?;
        serde_json::to_value(yaml).map_err(|e| e.to_string())
    }
}

fn namespace_from_path(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').collect();
    parts
        .windows(2)
        .find(|w| w[0].eq_ignore_ascii_case("contents"))
        .map(|w| w[1].to_string())
        .unwrap_or_else(|| "craftengine".into())
}

fn walk_definition(
    path: &str,
    namespace: &str,
    value: &Value,
    output: &mut ParseOutput,
    diagnostics: &Diagnostics,
) {
    match value {
        Value::Object(object) => {
            if looks_like_resource(object) {
                parse_resource(path, namespace, object, output, diagnostics);
            }
            for (key, child) in object {
                if child.is_object() {
                    let child_path = format!("{path}#{key}");
                    walk_definition(&child_path, namespace, child, output, diagnostics);
                } else if child.is_array() {
                    if let Some(items) = child.as_array() {
                        for (i, item) in items.iter().enumerate() {
                            walk_definition(
                                &format!("{path}#{key}[{i}]"),
                                namespace,
                                item,
                                output,
                                diagnostics,
                            );
                        }
                    }
                }
            }
        }
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                walk_definition(
                    &format!("{path}[{i}]"),
                    namespace,
                    item,
                    output,
                    diagnostics,
                );
            }
        }
        _ => diagnostics.warn(
            ADAPTER_ID,
            "unsupported_definition_shape",
            format!("{path} is not an object or array"),
        ),
    }
}

fn looks_like_resource(object: &Map<String, Value>) -> bool {
    [
        "id",
        "name",
        "type",
        "kind",
        "item",
        "block",
        "furniture",
        "model",
        "item_model",
        "geometry",
        "texture",
        "icon",
        "sound",
        "font",
        "glyphs",
    ]
    .iter()
    .any(|k| object.contains_key(*k))
}

fn resource_id(path: &str, namespace: &str, object: &Map<String, Value>) -> String {
    let fallback = path
        .rsplit('/')
        .next()
        .unwrap_or("resource")
        .split('.')
        .next()
        .unwrap_or("resource");
    let raw = string_field(object, &["id", "name"]).unwrap_or_else(|| fallback.to_string());
    if raw.contains(':') {
        raw
    } else {
        format!("{namespace}:{raw}")
    }
}

fn string_field(object: &Map<String, Value>, names: &[&str]) -> Option<String> {
    names
        .iter()
        .find_map(|name| object.get(*name).and_then(Value::as_str).map(str::to_owned))
}

fn nested_string(object: &Map<String, Value>, names: &[&str]) -> Option<String> {
    string_field(object, names).or_else(|| {
        names.iter().find_map(|name| {
            object
                .get(*name)
                .and_then(|v| v.as_object())
                .and_then(|o| string_field(o, &["id", "path", "name"]))
        })
    })
}

fn parse_resource(
    path: &str,
    namespace: &str,
    object: &Map<String, Value>,
    output: &mut ParseOutput,
    diagnostics: &Diagnostics,
) {
    let id = resource_id(path, namespace, object);
    let kind = string_field(object, &["type", "kind"])
        .unwrap_or_default()
        .to_ascii_lowercase();
    let model_value = object
        .get("model")
        .or_else(|| object.get("item_model"))
        .or_else(|| object.get("geometry"));
    if kind.contains("block") || object.contains_key("block") {
        output.ir.blocks.insert(
            id.clone(),
            BlockIr {
                id: id.clone(),
                base_vanilla_block: object
                    .get("block")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                model_id: model_id(model_value, &id),
                source: ADAPTER_ID.into(),
                metadata: Value::Object(object.clone()),
            },
        );
    } else if kind.contains("furniture") || object.contains_key("furniture") {
        output.ir.furniture.insert(
            id.clone(),
            FurnitureIr {
                id: id.clone(),
                model_id: model_id(model_value, &id),
                base_vanilla_entity: object
                    .get("entity")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                source: ADAPTER_ID.into(),
                metadata: Value::Object(object.clone()),
            },
        );
    } else if kind.contains("item") || object.contains_key("item") || model_value.is_some() {
        output.ir.items.insert(
            id.clone(),
            ItemIr {
                id: id.clone(),
                base_vanilla_item: object
                    .get("item")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .into(),
                model_id: model_id(model_value, &id),
                source: ADAPTER_ID.into(),
                ..Default::default()
            },
        );
    }
    if let Some(model) = model_value.and_then(Value::as_object) {
        parse_model(&id, model, output);
    }
    if let Some(texture) = nested_string(object, &["texture", "icon"]) {
        let t = TextureIr::from_pack(&texture, &[], ADAPTER_ID);
        output.ir.textures.insert(t.id.clone(), t);
    }
    if let Some(sound) = nested_string(object, &["sound"]) {
        output.ir.sounds.insert(
            id.clone(),
            SoundIr {
                id: id.clone(),
                files: vec![sound],
                source: ADAPTER_ID.into(),
                ..Default::default()
            },
        );
    }
    if object.contains_key("font") || object.contains_key("glyphs") {
        parse_font(&id, object, output, diagnostics);
    }
    if !looks_like_typed(object) {
        output.ir.unknown_resources.insert(
            id.clone(),
            UnknownResourceIr {
                id: id.clone(),
                path: path.into(),
                source: ADAPTER_ID.into(),
                value: Value::Object(object.clone()),
            },
        );
    }
}

fn looks_like_typed(o: &Map<String, Value>) -> bool {
    [
        "item",
        "block",
        "furniture",
        "model",
        "item_model",
        "geometry",
        "texture",
        "icon",
        "sound",
        "font",
        "glyphs",
    ]
    .iter()
    .any(|k| o.contains_key(*k))
}
fn model_id(value: Option<&Value>, fallback: &str) -> Option<String> {
    value.map(|v| {
        v.as_str()
            .map(str::to_owned)
            .or_else(|| v.get("id").and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_else(|| fallback.into())
    })
}

fn parse_model(id: &str, model: &Map<String, Value>, output: &mut ParseOutput) {
    let mut java = JavaModel {
        id: string_field(model, &["id"]).unwrap_or_else(|| id.into()),
        parent: string_field(model, &["parent"]),
        source: ADAPTER_ID.into(),
        ..Default::default()
    };
    if let Some(textures) = model.get("textures").and_then(Value::as_object) {
        java.textures = textures
            .iter()
            .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.into())))
            .collect();
    }
    output.ir.java_models.insert(java.id.clone(), java);
}

fn parse_font(
    id: &str,
    object: &Map<String, Value>,
    output: &mut ParseOutput,
    diagnostics: &Diagnostics,
) {
    let font_id = nested_string(object, &["font"]).unwrap_or_else(|| id.into());
    let mut font = GlyphFont {
        id: font_id.clone(),
        source: ADAPTER_ID.into(),
        ..Default::default()
    };
    if let Some(glyphs) = object.get("glyphs").and_then(Value::as_object) {
        for (code, value) in glyphs {
            if let Some(g) = glyph_from_value(code, value, diagnostics) {
                font.glyphs.insert(code.clone(), g);
            }
        }
    }
    output.ir.fonts.insert(font.id.clone(), font);
}

fn glyph_from_value(
    code: &str,
    value: &Value,
    diagnostics: &Diagnostics,
) -> Option<GlyphDefinition> {
    let o = value.as_object()?;
    let cp = u32::from_str_radix(code.trim_start_matches("0x"), 16)
        .or_else(|_| code.parse())
        .ok()?;
    let texture = nested_string(o, &["texture", "image"])?;
    Some(GlyphDefinition {
        codepoint: cp,
        texture: GlyphTexture {
            path: texture,
            cell: None,
        },
        width: o.get("width").and_then(Value::as_u64).unwrap_or(0) as u32,
        height: o.get("height").and_then(Value::as_u64).unwrap_or(0) as u32,
        ascent: o.get("ascent").and_then(Value::as_i64).unwrap_or(0) as i32,
        advance: o.get("advance").and_then(Value::as_i64).map(|n| n as i32),
        source: ADAPTER_ID.into(),
    })
    .or_else(|| {
        diagnostics.warn(
            ADAPTER_ID,
            "invalid_glyph",
            format!("glyph {code} has no usable texture"),
        );
        None
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn namespace_is_read_from_contents_path() {
        assert_eq!(namespace_from_path("contents/demo/items.yml"), "demo");
    }
    #[test]
    fn ids_are_namespaced() {
        let mut o = Map::new();
        o.insert("id".into(), Value::String("ruby".into()));
        assert_eq!(resource_id("x.yml", "demo", &o), "demo:ruby");
    }
}
