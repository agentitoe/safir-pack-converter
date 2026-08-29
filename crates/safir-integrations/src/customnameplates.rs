//! CustomNameplates adapter: normalize font/glyph/nameplate resources.

use safir_core::analyzer::{Confidence, PluginFinding};
use safir_core::engine::{ParseOutput, ResourcePackAdapter};
use safir_core::error::{Diagnostics, Result};
use safir_core::ir::{
    GlyphDefinition, GlyphFont, GlyphTexture, NameplateComponent, NameplateIr, TextAlignment,
    TextureIr, UnknownResourceIr,
};
use safir_core::pack::PackContext;
use serde_json::{Map, Value};

pub const ADAPTER_ID: &str = "customnameplates";
#[derive(Debug, Default)]
pub struct CustomNameplatesAdapter;

impl ResourcePackAdapter for CustomNameplatesAdapter {
    fn id(&self) -> &'static str {
        ADAPTER_ID
    }
    fn name(&self) -> &'static str {
        "CustomNameplates"
    }
    fn detect(&self, ctx: &PackContext) -> PluginFinding {
        let evidence: Vec<String> = ctx
            .paths()
            .into_iter()
            .filter(|p| {
                let l = p.to_ascii_lowercase();
                l.contains("customnameplate")
                    || l.contains("nameplates/")
                    || l.contains("character-images/")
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
        let d = Diagnostics::new();
        let mut out = ParseOutput::default();
        for file in ctx.iter().filter(|f| is_definition(&f.path)) {
            let value = match parse_value(&file.bytes, &file.path) {
                Ok(v) => v,
                Err(e) => {
                    d.warn(
                        ADAPTER_ID,
                        "invalid_definition",
                        format!("{}: {e}", file.path),
                    );
                    continue;
                }
            };
            parse_document(&file.path, &value, &mut out, &d);
        }
        Ok(out)
    }
}
fn is_definition(p: &str) -> bool {
    let l = p.to_ascii_lowercase();
    (l.contains("customnameplate")
        || l.contains("nameplates/")
        || l.contains("font")
        || l.contains("glyph"))
        && (l.ends_with(".json") || l.ends_with(".yml") || l.ends_with(".yaml"))
}
fn parse_value(b: &[u8], p: &str) -> std::result::Result<Value, String> {
    if p.to_ascii_lowercase().ends_with(".json") {
        serde_json::from_slice(b).map_err(|e| e.to_string())
    } else {
        let y: serde_yaml::Value = serde_yaml::from_slice(b).map_err(|e| e.to_string())?;
        serde_json::to_value(y).map_err(|e| e.to_string())
    }
}
fn parse_document(path: &str, value: &Value, out: &mut ParseOutput, d: &Diagnostics) {
    let Some(root) = value.as_object() else {
        return;
    };
    let mut glyphs = Vec::new();
    collect_glyph_objects(root, &mut glyphs);
    if !glyphs.is_empty() {
        let id = root
            .get("id")
            .or_else(|| root.get("name"))
            .and_then(Value::as_str)
            .or_else(|| {
                root.get("font")
                    .and_then(|v| v.get("id"))
                    .and_then(Value::as_str)
            })
            .unwrap_or_else(|| {
                path.rsplit('/')
                    .next()
                    .unwrap_or("font")
                    .split('.')
                    .next()
                    .unwrap_or("font")
            });
        let mut font = GlyphFont {
            id: id.into(),
            source: ADAPTER_ID.into(),
            ..Default::default()
        };
        for (key, v) in glyphs {
            if let Some(g) = glyph(&key, v, d) {
                if font.glyphs.contains_key(&key) {
                    let old = key.clone();
                    let _ = font.remap_conflict(&old);
                    d.warn(
                        ADAPTER_ID,
                        "unicode_conflict",
                        format!("font '{}' remapped conflicting glyph '{}'", font.id, old),
                    );
                }
                font.glyphs.insert(key, g);
            }
        }
        out.ir.fonts.insert(font.id.clone(), font);
    }
    collect_texture_paths(root, out);
    if let Some(nameplate) = root.get("nameplate").or_else(|| root.get("layout")) {
        if let Some(layout) = parse_nameplate(path, nameplate, d) {
            out.ir.nameplates.insert(layout.id.clone(), layout);
        }
    }
    if !has_known_kind(root) {
        let id = format!("{}:{}", ADAPTER_ID, path);
        out.ir.unknown_resources.insert(
            id.clone(),
            UnknownResourceIr {
                id,
                path: path.into(),
                source: ADAPTER_ID.into(),
                value: value.clone(),
            },
        );
    }
}
fn collect_glyph_objects<'a>(o: &'a Map<String, Value>, out: &mut Vec<(String, &'a Value)>) {
    for (k, v) in o {
        if k.eq_ignore_ascii_case("glyphs") || k.eq_ignore_ascii_case("characters") {
            if let Some(g) = v.as_object() {
                out.extend(g.iter().map(|(key, val)| (key.clone(), val)))
            }
        }
        if let Some(n) = v.as_object() {
            collect_glyph_objects(n, out)
        }
    }
}
fn glyph(key: &str, v: &Value, d: &Diagnostics) -> Option<GlyphDefinition> {
    let o = v.as_object()?;
    let cp = parse_codepoint(key)?;
    let texture = o
        .get("texture")
        .or_else(|| o.get("image"))
        .or_else(|| o.get("file"))
        .and_then(Value::as_str);
    let Some(texture) = texture else {
        d.warn(
            ADAPTER_ID,
            "glyph_texture_missing",
            format!("glyph {key} has no texture"),
        );
        return None;
    };
    Some(GlyphDefinition {
        codepoint: cp,
        texture: GlyphTexture {
            path: texture.into(),
            cell: None,
        },
        width: number(o, "width").unwrap_or(0.) as u32,
        height: number(o, "height").unwrap_or(0.) as u32,
        ascent: number(o, "ascent").unwrap_or(0.) as i32,
        advance: number(o, "advance").map(|n| n as i32),
        source: ADAPTER_ID.into(),
    })
}
fn parse_codepoint(s: &str) -> Option<u32> {
    let s = s.trim().trim_start_matches("U+").trim_start_matches("0x");
    u32::from_str_radix(s, 16).or_else(|_| s.parse()).ok()
}
fn collect_texture_paths(o: &Map<String, Value>, out: &mut ParseOutput) {
    for (k, v) in o {
        if (k.eq_ignore_ascii_case("texture")
            || k.eq_ignore_ascii_case("image")
            || k.eq_ignore_ascii_case("file"))
            && v.as_str().is_some()
        {
            let p = v.as_str().unwrap_or_default();
            let t = TextureIr::from_pack(p, &[], ADAPTER_ID);
            out.ir.textures.insert(t.id.clone(), t);
        }
        if let Some(n) = v.as_object() {
            collect_texture_paths(n, out)
        }
    }
}
fn parse_nameplate(path: &str, value: &Value, d: &Diagnostics) -> Option<NameplateIr> {
    let object = value.as_object()?;
    let id = object
        .get("id")
        .or_else(|| object.get("name"))
        .and_then(Value::as_str)
        .unwrap_or_else(|| path.rsplit('/').next().unwrap_or("nameplate"))
        .to_owned();
    let mut components = Vec::new();
    let entries = object
        .get("components")
        .or_else(|| object.get("elements"))
        .and_then(Value::as_array);
    if let Some(entries) = entries {
        for (index, entry) in entries.iter().enumerate() {
            let Some(component) = entry.as_object() else {
                d.warn(
                    ADAPTER_ID,
                    "invalid_component",
                    format!("{id} component {index} is not an object"),
                );
                continue;
            };
            let texture = component
                .get("texture")
                .or_else(|| component.get("image"))
                .and_then(Value::as_str)
                .map(|p| GlyphTexture {
                    path: p.into(),
                    cell: None,
                });
            let text = component
                .get("text")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let offset = pair_i32(
                component
                    .get("offset")
                    .or_else(|| component.get("position")),
            )
            .unwrap_or([0, 0]);
            let scale = pair_f32(component.get("scale")).unwrap_or([1., 1.]);
            let alignment = match component
                .get("alignment")
                .and_then(Value::as_str)
                .unwrap_or("left")
                .to_ascii_lowercase()
                .as_str()
            {
                "center" => TextAlignment::Center,
                "right" => TextAlignment::Right,
                _ => TextAlignment::Left,
            };
            components.push(NameplateComponent {
                id: component
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("component")
                    .to_owned(),
                texture,
                text,
                offset,
                scale,
                alignment,
            });
        }
    }
    Some(NameplateIr {
        id,
        components,
        source: ADAPTER_ID.into(),
    })
}
fn pair_i32(v: Option<&Value>) -> Option<[i32; 2]> {
    let a = v?.as_array()?;
    Some([a.first()?.as_i64()? as i32, a.get(1)?.as_i64()? as i32])
}
fn pair_f32(v: Option<&Value>) -> Option<[f32; 2]> {
    let a = v?.as_array()?;
    Some([a.first()?.as_f64()? as f32, a.get(1)?.as_f64()? as f32])
}
fn has_known_kind(o: &Map<String, Value>) -> bool {
    [
        "glyphs",
        "characters",
        "font",
        "nameplate",
        "texture",
        "image",
    ]
    .iter()
    .any(|k| o.contains_key(*k))
}
fn number(o: &Map<String, Value>, k: &str) -> Option<f64> {
    o.get(k).and_then(Value::as_f64)
}
