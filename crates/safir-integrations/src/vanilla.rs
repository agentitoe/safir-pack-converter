//! Vanilla resource-pack adapter.
//!
//! Parses the public Java resource-pack format (models, fonts, sounds) into
//! the Safir IR. Tolerant by design: malformed files warn instead of
//! aborting (spec sections 7/23).

use std::collections::BTreeMap;

use rayon::prelude::*;
use safir_core::analyzer::{Confidence, PluginFinding};
use safir_core::engine::{ParseOutput, ResourcePackAdapter};
use safir_core::error::{Diagnostics, Result, SafirError};
use safir_core::ir::{
    DisplayTransform, ElementFace, ElementRotation, GlyphDefinition, GlyphFont, GlyphTexture,
    ItemIr, ItemOverride, JavaElement, JavaModel, SoundIr, TextureIr,
};
use safir_core::pack::PackContext;

/// Adapter id used by CLI filters.
pub const ADAPTER_ID: &str = "vanilla";

/// Parses plain `assets/<ns>/...` packs into IR.
#[derive(Debug, Default)]
pub struct VanillaAdapter;

impl ResourcePackAdapter for VanillaAdapter {
    fn id(&self) -> &'static str {
        ADAPTER_ID
    }

    fn name(&self) -> &'static str {
        "Vanilla Resource Pack"
    }

    fn detect(&self, ctx: &PackContext) -> PluginFinding {
        let detected = ctx.contains("pack.mcmeta") || !ctx.find_prefix("assets/").is_empty();
        PluginFinding {
            id: ADAPTER_ID.into(),
            name: "Vanilla Resource Pack".into(),
            confidence: if detected {
                Confidence::High
            } else {
                Confidence::Low
            },
            evidence: vec![if detected {
                "pack.mcmeta / assets tree present".into()
            } else {
                "no assets/ content found".into()
            }],
        }
    }

    fn parse(&self, ctx: &PackContext) -> Result<ParseOutput> {
        let diagnostics = Diagnostics::new();
        let mut output = ParseOutput::default();

        collect_textures(ctx, &diagnostics, &mut output);
        collect_models(ctx, &diagnostics, &mut output);
        collect_fonts(ctx, &diagnostics, &mut output);
        collect_sounds(ctx, &diagnostics, &mut output);

        if output.ir.textures.is_empty()
            && output.ir.java_models.is_empty()
            && output.ir.fonts.is_empty()
            && output.ir.sounds.is_empty()
        {
            return Err(SafirError::InvalidStructure {
                path: "assets/**".into(),
                reason: "no recognizable vanilla resources found".into(),
            });
        }
        Ok(output)
    }
}

/// Split `assets/<ns>/<after><rest>` into `(namespace, rest)`.
fn namespace_and_tail(path: &str, after: &str) -> Option<(String, String)> {
    let rest = path.strip_prefix("assets/")?;
    let (namespace, tail) = rest.split_once('/')?;
    let tail = tail.strip_prefix(after)?;
    Some((namespace.to_string(), tail.to_string()))
}

fn pack_relative_id(path: &str) -> String {
    path.trim_end_matches(".png").replace('\\', "/")
}

fn collect_textures(ctx: &PackContext, diagnostics: &Diagnostics, output: &mut ParseOutput) {
    let snapshots: Vec<(String, Vec<u8>)> = ctx
        .iter()
        .filter(|f| f.path.ends_with(".png"))
        .map(|f| (f.path.clone(), f.bytes))
        .collect();

    type TextureInfo = (String, Vec<u8>, Option<u32>, Option<u32>);
    let infos: Vec<TextureInfo> = snapshots
        .par_iter()
        .map(|(path, bytes)| {
            let cursor = std::io::Cursor::new(bytes.as_slice());
            let dims = image::ImageReader::new(cursor)
                .with_guessed_format()
                .ok()
                .and_then(|reader| reader.into_dimensions().ok());
            (
                path.clone(),
                bytes.clone(),
                dims.map(|d| d.0),
                dims.map(|d| d.1),
            )
        })
        .collect();

    for (path, bytes, width, height) in infos {
        if !path.contains("/textures/") {
            continue;
        }
        // assets/<ns>/textures/<tail>  →  <ns>:<tail>
        let Some((namespace, tail)) = namespace_and_tail(&path, "textures/") else {
            tracing::debug!(%path, "texture outside expected layout");
            continue;
        };
        let id = format!("{namespace}:{tail}");
        let source_copy = path.clone();
        let _ = diagnostics;
        output.ir.textures.insert(
            id.clone(),
            TextureIr {
                id,
                source_path: source_copy,
                width,
                height,
                has_alpha: None,
                frames: None,
                content_hash: safir_core::util::sha256_hex(&bytes),
                source: ADAPTER_ID.into(),
            },
        );
    }
    let _ = pack_relative_id;
}

fn collect_models(ctx: &PackContext, diagnostics: &Diagnostics, output: &mut ParseOutput) {
    for file in ctx
        .iter()
        .filter(|f| f.path.contains("/models/") && f.path.ends_with(".json"))
    {
        let Some((namespace, tail)) = namespace_and_tail(&file.path, "models/") else {
            continue;
        };
        let model_id = format!("{namespace}:{}", tail.trim_end_matches(".json"));

        let value: serde_json::Value = match serde_json::from_slice(&file.bytes) {
            Ok(v) => v,
            Err(e) => {
                diagnostics.warn(
                    ADAPTER_ID,
                    "malformed_model_json",
                    format!("skipped '{}': {e}", file.path),
                );
                continue;
            }
        };

        let mut model = JavaModel {
            id: model_id,
            ..Default::default()
        };
        match value.get("parent") {
            Some(serde_json::Value::String(parent)) => {
                if parent.starts_with("builtin/")
                    || parent.starts_with("item/handheld_rod_mirrored")
                {
                    model.add_unresolved(parent.clone());
                } else {
                    model.parent = Some(parent.clone());
                }
            }
            Some(other) => {
                diagnostics.warn(
                    ADAPTER_ID,
                    "unexpected_parent_type",
                    format!("'{}' parent is not a string ({other})", model.id),
                );
            }
            None => {}
        }

        if let Some(textures) = value.get("textures").and_then(serde_json::Value::as_object) {
            for (alias, reference) in textures {
                if let Some(reference) = reference.as_str() {
                    model.textures.insert(alias.clone(), reference.to_string());
                } else {
                    diagnostics.warn(
                        ADAPTER_ID,
                        "malformed_texture_reference",
                        format!("'{}' texture '{alias}' should be a string", model.id),
                    );
                }
            }
        }

        if let Some(display_value) = value.get("display") {
            match serde_json::from_value::<BTreeMap<String, DisplayTransform>>(
                display_value.clone(),
            ) {
                Ok(map) => model.display = map,
                Err(e) => diagnostics.warn(
                    ADAPTER_ID,
                    "malformed_display_section",
                    format!("'{}' display: {e}", model.id),
                ),
            }
        }

        for raw_element in value
            .get("elements")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(element) = parse_element(raw_element, &model.id, diagnostics) {
                model.elements.push(element);
            }
        }

        if let Some(overrides) = value.get("overrides").and_then(serde_json::Value::as_array)
            && !overrides.is_empty()
        {
            let item = to_item_ir(&model.id, overrides, diagnostics);
            output.ir.items.insert(item.id.clone(), item);
        }

        output.ir.java_models.insert(model.id.clone(), model);
    }
}

fn parse_element(
    value: &serde_json::Value,
    owner: &str,
    diagnostics: &Diagnostics,
) -> Option<JavaElement> {
    let obj = value.as_object()?;
    let point = |key: &str| -> [f32; 3] {
        obj.get(key)
            .and_then(serde_json::Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(f64_num)
                    .map(|n| n as f32)
                    .collect::<Vec<_>>()
            })
            .filter(|v| v.len() == 3)
            .map(|v| [v[0], v[1], v[2]])
            .unwrap_or_default()
    };
    let mut element = JavaElement {
        from: point("from"),
        to: point("to"),
        shade: obj
            .get("shade")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or_default(),
        ..Default::default()
    };

    if let Some(rotation) = obj.get("rotation").and_then(serde_json::Value::as_object) {
        element.rotation = Some(ElementRotation {
            origin: rotation
                .get("origin")
                .and_then(serde_json::Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(f64_num)
                        .map(|n| n as f32)
                        .collect::<Vec<_>>()
                })
                .filter(|v| v.len() == 3)
                .map(|v| [v[0], v[1], v[2]])
                .unwrap_or_default(),
            axis: rotation
                .get("axis")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("y")
                .into(),
            angle: rotation
                .get("angle")
                .and_then(f64_num)
                .map(|a| a as f32)
                .unwrap_or_default(),
        });
    }

    for (face_name, face_value) in obj
        .get("faces")
        .and_then(serde_json::Value::as_object)?
        .iter()
    {
        let Some(face_obj) = face_value.as_object() else {
            diagnostics.warn(
                ADAPTER_ID,
                "malformed_face",
                format!("'{owner}' face '{face_name}' is not an object"),
            );
            continue;
        };
        /* let face_obj = face_value.as_object().ok_or_else(|| {
            diagnostics.warn(
                ADAPTER_ID,
                "malformed_face",
                format!("'{owner}' face '{face_name}' is not an object"),
            );
        })?; */
        let uv = face_obj
            .get("uv")
            .and_then(serde_json::Value::as_array)
            .map(|uv| {
                [
                    uv.first().and_then(f64_num).unwrap_or_default() as f32,
                    uv.get(1).and_then(f64_num).unwrap_or_default() as f32,
                    uv.get(2).and_then(f64_num).unwrap_or_default() as f32,
                    uv.get(3).and_then(f64_num).unwrap_or_default() as f32,
                ]
            });
        element.faces.insert(
            face_name.clone(),
            ElementFace {
                texture: face_obj
                    .get("texture")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string),
                uv,
                rotation: face_obj
                    .get("rotation")
                    .and_then(f64_num)
                    .map(|r| r as u8)
                    .unwrap_or_default(),
                cullface: face_obj
                    .get("cullface")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string),
            },
        );
    }
    Some(element)
}

fn f64_num(v: &serde_json::Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_i64().map(|n| n as f64))
}

fn to_item_ir(
    model_id: &str,
    overrides: &[serde_json::Value],
    diagnostics: &Diagnostics,
) -> ItemIr {
    let mut item = ItemIr {
        id: format!("safir:item_from_{model_id}"),
        base_vanilla_item: String::new(),
        model_id: Some(model_id.to_string()),
        overrides: Vec::new(),
        source: ADAPTER_ID.into(),
    };
    for entry in overrides {
        let Some(entry_obj) = entry.as_object() else {
            continue;
        };
        let model = entry_obj
            .get("model")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        if model.is_empty() {
            continue;
        }
        let predicate = entry_obj
            .get("predicate")
            .and_then(serde_json::Value::as_object)
            .cloned()
            .unwrap_or_default();
        if predicate.is_empty() {
            diagnostics.info(
                ADAPTER_ID,
                "override_without_predicate",
                format!("override of '{model_id}' has empty predicate"),
            );
            continue;
        }
        let key = predicate
            .keys()
            .next()
            .cloned()
            .unwrap_or_else(|| "custom_model_data".into());
        let numeric = predicate
            .values()
            .next()
            .and_then(f64_num)
            .unwrap_or_default();
        item.overrides.push(ItemOverride {
            predicate: key,
            value: numeric,
            model_id: model.to_string(),
        });
    }
    item
}

fn collect_fonts(ctx: &PackContext, diagnostics: &Diagnostics, output: &mut ParseOutput) {
    for file in ctx
        .iter()
        .filter(|f| f.path.contains("/font/") && f.path.ends_with(".json"))
    {
        let Some((namespace, tail)) = namespace_and_tail(&file.path, "font/") else {
            continue;
        };
        let font_id = format!("{namespace}:{}", tail.trim_end_matches(".json"));
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(&file.bytes) else {
            diagnostics.warn(
                ADAPTER_ID,
                "malformed_font_json",
                format!("skipped '{}'", file.path),
            );
            continue;
        };

        let mut font = GlyphFont {
            id: font_id.clone(),
            glyphs: Default::default(),
            source: ADAPTER_ID.into(),
            ..Default::default()
        };
        let providers = value.get("providers").and_then(serde_json::Value::as_array);
        let Some(providers) = providers else {
            diagnostics.warn(
                ADAPTER_ID,
                "font_without_providers",
                format!("'{}' lacks providers", file.path),
            );
            continue;
        };
        for provider in providers {
            let kind = provider
                .get("type")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            match kind {
                "bitmap" => push_bitmap_glyphs(provider, &mut font),
                other @ ("ttf" | "msdf" | "unihex" | "reference") => diagnostics.info(
                    ADAPTER_ID,
                    "unsupported_glyph_provider",
                    format!("provider type '{other}' handled from Phase 6"),
                ),
                unknown => diagnostics.warn(
                    ADAPTER_ID,
                    "unknown_glyph_provider",
                    format!("unknown glyph provider '{unknown}' in '{font_id}'"),
                ),
            }
        }
        for duplicate in font.duplicate_codepoints() {
            diagnostics.warn(
                ADAPTER_ID,
                "duplicate_glyph_codepoint",
                format!("font '{font_id}' binds '{duplicate}' more than once"),
            );
        }
        output.ir.fonts.insert(font.id.clone(), font);
    }
}

fn push_bitmap_glyphs(provider: &serde_json::Value, font: &mut GlyphFont) {
    let file = provider
        .get("file")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .to_string();
    if file.is_empty() {
        return;
    }
    let ascent = provider.get("ascent").and_then(f64_num).unwrap_or_default();
    let height = provider.get("height").and_then(f64_num).unwrap_or_default();
    let chars: Vec<String> = provider
        .get("chars")
        .and_then(serde_json::Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(serde_json::Value::as_str)
                .flat_map(str::chars)
                .map(u32::from)
                .map(|codepoint| format!("\\u{codepoint:04X}"))
                .collect()
        })
        .unwrap_or_default();

    for codepoint in chars {
        if codepoint == "\\u{0020}" {
            continue;
        }
        let hex_key = codepoint.clone();
        font.glyphs
            .entry(hex_key.clone())
            .or_insert(GlyphDefinition {
                codepoint: u32::from_str_radix(codepoint.trim_start_matches("\\u"), 16)
                    .unwrap_or_default(),
                texture: GlyphTexture {
                    path: file.clone(),
                    cell: None,
                },
                width: 0,
                height: height.round() as u32,
                ascent: ascent.round() as i32,
                advance: None,
                source: ADAPTER_ID.into(),
            });
    }
}

fn collect_sounds(ctx: &PackContext, diagnostics: &Diagnostics, output: &mut ParseOutput) {
    for file in ctx.iter().filter(|f| f.path.ends_with("/sounds.json")) {
        let namespace = file
            .path
            .split('/')
            .nth(1)
            .unwrap_or("minecraft")
            .to_string();
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(&file.bytes) else {
            diagnostics.warn(
                ADAPTER_ID,
                "malformed_sounds_json",
                format!("skipped '{}'", file.path),
            );
            continue;
        };
        let Some(events) = value.as_object() else {
            continue;
        };
        for (key, definition) in events {
            let definition_obj = definition.as_object();
            let mut sound = SoundIr {
                id: format!("{namespace}:{key}"),
                files: Vec::new(),
                stream: None,
                category: definition_obj
                    .and_then(|o| o.get("category"))
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string),
                source: ADAPTER_ID.into(),
            };
            let variants = definition
                .get("sounds")
                .and_then(serde_json::Value::as_array)
                .cloned()
                .unwrap_or_default();
            for variant in &variants {
                let name = variant
                    .as_object()
                    .and_then(|o| o.get("name"))
                    .and_then(serde_json::Value::as_str)
                    .or_else(|| variant.as_str());
                let stream_flag = variant
                    .as_object()
                    .and_then(|o| o.get("stream"))
                    .and_then(serde_json::Value::as_bool);
                if let Some(stream_flag) = stream_flag
                    && sound.stream.is_none()
                {
                    sound.stream = Some(stream_flag);
                }
                let Some(name) = name else { continue };
                // Vanilla sound references may omit the extension.
                for candidate in [
                    format!("assets/{namespace}/sounds/{name}.ogg"),
                    format!("assets/{namespace}/sounds/{name}.fsb"),
                    format!("sounds/{name}.ogg"),
                    format!("sounds/{name}.fsb"),
                ] {
                    if ctx.contains(&candidate) {
                        sound.files.push(candidate);
                        break;
                    }
                }
                if sound.files.is_empty() {
                    diagnostics.warn(
                        ADAPTER_ID,
                        "missing_sound_file",
                        format!("sound '{}' references missing '{name}'", sound.id),
                    );
                }
            }
            if variants.is_empty() {
                diagnostics.warn(
                    ADAPTER_ID,
                    "sound_without_variants",
                    format!("sound event '{}' declares no sources", sound.id),
                );
            }
            output.ir.sounds.insert(sound.id.clone(), sound);
        }
    }
}
