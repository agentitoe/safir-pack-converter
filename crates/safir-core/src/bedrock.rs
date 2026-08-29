//! Minimal Bedrock generator (Phase 1 of spec section 34).
//!
//! Produces a structurally valid Bedrock resource pack:
//! * `manifest.json` with fresh UUIDs,
//! * texture copies renamed for Bedrock,
//! * `textures/item_texture.json` for item-like textures,
//! * `models/entity/*.geo.json` rebuilt from [`crate::ir::GeometryIr`],
//! * `animations/animations.json`,
//! * passthrough of `texts/*` and pack icon.
//!
//! Attachables/render controllers arrive in later phases.

use std::io::Write;

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::ir::{SafirIr, bedrock_texture_name};
use crate::pack::PackContext;

/// User-tunable manifest metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BedrockPackConfig {
    /// Header display name.
    pub name: String,
    /// Header description shown in game.
    pub description: String,
    /// `[major, minor, patch]`.
    pub version: [u32; 3],
    /// Minimum supported engine version (`[1, 20, 60]` typical baseline).
    pub min_engine_version: [u32; 3],
}

impl Default for BedrockPackConfig {
    fn default() -> Self {
        Self {
            name: "Converted Bedrock Pack".into(),
            description: "Safir Pack Converter output".into(),
            version: [1, 0, 0],
            min_engine_version: [1, 20, 60],
        }
    }
}

/// Everything produced for one conversion, held in memory before writing.
#[derive(Debug, Default)]
pub struct GeneratedPack {
    /// `(pack-relative-path, bytes)` sorted by path.
    pub files: Vec<(String, Vec<u8>)>,
}

impl GeneratedPack {
    /// Insert a file, keeping ordering stable-ish (sorted lazily on write).
    fn add(&mut self, path: impl Into<String>, bytes: Vec<u8>) {
        self.files.push((path.into(), bytes));
    }

    /// Serialize the whole pack as a `.mcpack`/ZIP archive.
    ///
    /// # Errors
    /// Propagates ZIP writing failures.
    pub fn write_zip(&self, out_path: impl AsRef<std::path::Path>) -> Result<()> {
        let mut files = self.files.clone();
        files.sort_by(|a, b| a.0.cmp(&b.0));
        let file = std::fs::File::create(out_path)?;
        let mut writer = zip::ZipWriter::new(std::io::BufWriter::new(file));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, bytes) in &files {
            writer.start_file(name.clone(), options)?;
            writer.write_all(bytes)?;
        }
        writer.finish()?;
        Ok(())
    }

    /// Materialize as a directory tree (handy for debugging).
    ///
    /// # Errors
    /// Propagates filesystem errors.
    pub fn write_directory(&self, dir: impl AsRef<std::path::Path>) -> Result<()> {
        let dir = dir.as_ref();
        std::fs::create_dir_all(dir)?;
        for (name, bytes) in &self.files {
            let full = dir.join(name);
            if let Some(parent) = full.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(full, bytes)?;
        }
        Ok(())
    }
}

/// Path used for one copied texture.
fn bedrock_texture_path(java_source_path: &str, fallback_id: &str) -> String {
    // assets/<ns>/textures/<rest>  ->  textures/<ns>/<rest>
    if let Some(rest) = java_source_path.strip_prefix("assets/")
        && let Some(stripped) = rest.strip_prefix("textures/")
    {
        return format!("textures/{stripped}");
    }
    format!("textures/safir/{}.png", bedrock_texture_name(fallback_id))
}

fn bedrock_texture_target(id: &str) -> String {
    let leaf = id.rsplit(['/', ':']).next().unwrap_or("texture");
    format!("textures/safir/{leaf}.png")
}

/// Build the entire Bedrock pack from IR plus the untouched source context.
///
/// Missing assets referenced by the IR produce warnings through `diagnostics`
/// instead of aborting, following spec section 23.
pub fn generate(
    ir: &SafirIr,
    ctx: &PackContext,
    config: &BedrockPackConfig,
    diagnostics: &crate::error::Diagnostics,
) -> Result<GeneratedPack> {
    let mut pack = GeneratedPack::default();

    // 1. Manifest ------------------------------------------------------------
    let header_uuid = uuid::Uuid::new_v4();
    let module_uuid = uuid::Uuid::new_v4();
    let manifest = serde_json::json!({
        "format_version": 2,
        "header": {
            "description": config.description,
            "name": config.name,
            "uuid": header_uuid.to_string(),
            "version": config.version,
            "min_engine_version": config.min_engine_version,
        },
        "modules": [
            {
                "type": "resources",
                "uuid": module_uuid.to_string(),
                "version": config.version,
            }
        ]
    });
    pack.add("manifest.json", serde_json::to_vec_pretty(&manifest)?);

    // 2. Textures ------------------------------------------------------------
    let mut used_targets: indexmap::IndexMap<String, String> = indexmap::IndexMap::new();
    for texture in ir.textures.values() {
        let Some(source) = ctx.get(&texture.source_path) else {
            diagnostics.warn(
                "bedrock",
                "missing_texture",
                format!(
                    "texture '{}' points at missing file '{}'",
                    texture.id, texture.source_path
                ),
            );
            continue;
        };
        let base = if texture.source_path.contains("/textures/") {
            let tail = texture
                .source_path
                .split("/textures/")
                .nth(1)
                .unwrap_or(&texture.source_path);
            let tail = tail.strip_prefix("minecraft/").unwrap_or(tail);
            format!("textures/{tail}")
        } else {
            bedrock_texture_path(&texture.source_path, &texture.id)
        };
        // Resolve collisions deterministically: same id -> same content merge.
        let target = if used_targets.contains_key(&base) {
            diagnostics.warn(
                "bedrock",
                "duplicate_texture_target",
                format!("two sources map onto {base}; keeping first"),
            );
            continue;
        } else if base.ends_with("/gui/") || base.contains(".mcmeta") {
            continue;
        } else {
            base
        };
        used_targets.insert(target.clone(), texture.id.clone());
        pack.add(target, source.bytes);
    }
    let _ = bedrock_texture_target; // reserved for attachable icon naming

    // 3. Item icons ----------------------------------------------------------
    let mut item_icons = serde_json::Map::new();
    for (id, _) in ir.items.iter() {
        let short = bedrock_texture_name(id);
        let candidates = ctx
            .iter()
            .filter(|f| f.path.contains("/textures/item/"))
            .collect::<Vec<_>>();
        if let Some(matching) = candidates
            .into_iter()
            .find(|f| f.path.contains(short.trim_end_matches("_icon")))
        {
            let dst = format!(
                "textures/{}",
                &matching.path[matching.path.find("textures/").unwrap_or_default()..]
            );
            item_icons.insert(short.clone(), serde_json::json!({ "textures": dst }));
        }
    }
    if !item_icons.is_empty() {
        let body = serde_json::json!({
            "resource_pack_name": config.name,
            "texture_name": "atlas.items",
            "texture_data": item_icons,
        });
        pack.add(
            "textures/item_texture.json",
            serde_json::to_vec_pretty(&body)?,
        );
    }

    // 4. Geometry ------------------------------------------------------------
    for (id, geometry) in &ir.geometries {
        let identifier = format!("geometry.{id}");
        let desc = serde_json::json!({
            "identifier": identifier,
            "texture_width": geometry.texture_width.max(1),
            "texture_height": geometry.texture_height.max(1),
            "visible_bounds_width": f64::from(geometry.visible_bounds[0]).max(1.0),
            "visible_bounds_height": f64::from(geometry.visible_bounds[1]).max(1.0),
            "visible_bounds_offset": [0.0, 1.0, 0.0],
        });
        let bones: Vec<serde_json::Value> = geometry
            .bones
            .iter()
            .map(|bone| {
                let mut object = serde_json::Map::new();
                object.insert("name".into(), serde_json::json!(bone.name));
                if let Some(parent) = &bone.parent {
                    object.insert("parent".into(), serde_json::json!(parent));
                }
                object.insert("pivot".into(), serde_json::json!(bone.pivot));
                if !bone.cubes.is_empty() {
                    let cubes: Vec<serde_json::Value> = bone
                        .cubes
                        .iter()
                        .map(|cube| {
                            let mut c = serde_json::Map::new();
                            c.insert("origin".into(), serde_json::json!(cube.origin));
                            c.insert("size".into(), serde_json::json!(cube.size));
                            if let Some(uv) = cube.uv {
                                c.insert("uv".into(), serde_json::json!(uv));
                            }
                            if !cube.face_uvs.is_empty() {
                                c.insert("face_uvs".into(), serde_json::json!(cube.face_uvs));
                            }
                            if let Some(rotation) = &cube.rotation {
                                c.insert(
                                    "rotation".into(),
                                    serde_json::json!({
                                        "origin": rotation.origin,
                                        "axis": rotation.axis,
                                        "angle": rotation.angle,
                                    }),
                                );
                            }
                            if let Some(inflate) = cube.inflate {
                                c.insert("inflate".into(), serde_json::json!(inflate));
                            }
                            serde_json::Value::Object(c)
                        })
                        .collect();
                    object.insert("cubes".into(), serde_json::json!(cubes));
                }
                serde_json::Value::Object(object)
            })
            .collect();
        let doc = serde_json::json!({
            "format_version": "1.12.0",
            "minecraft:geometry": [{ "description": desc, "bones": bones }]
        });
        let safe_id = id.replace(['/', ':'], "_");
        pack.add(
            format!("models/entity/{safe_id}.geo.json"),
            serde_json::to_vec_pretty(&doc)?,
        );
    }

    // 4b. Animated texture metadata ----------------------------------------
    let animated: serde_json::Map<String, serde_json::Value> = ir.textures.values().filter_map(|texture| {
        let frames = texture.frames.as_ref()?;
        Some((crate::ir::bedrock_texture_name(&texture.id), serde_json::json!({
            "textures": [format!("textures/{}/{}.png", "safir", crate::ir::bedrock_texture_name(&texture.id))],
            "frame_count": frames.count,
            "frame_time": frames.durations_ms.first().copied().unwrap_or(0),
            "interpolate": frames.interpolate,
        })))
    }).collect();
    if !animated.is_empty() {
        pack.add(
            "textures/texture_animations.json",
            serde_json::to_vec_pretty(&serde_json::json!({"texture_data": animated}))?,
        );
    }

    // 4c. Font/glyph resources -----------------------------------------------
    for font in ir.fonts.values() {
        let providers: Vec<serde_json::Value> = font
            .glyphs
            .values()
            .map(|glyph| {
                serde_json::json!({
                    "type": "bitmap", "file": glyph.texture.path, "ascent": glyph.ascent,
                    "chars": [char::from_u32(glyph.codepoint).unwrap_or('\u{FFFD}').to_string()]
                })
            })
            .collect();
        if !providers.is_empty() {
            let safe = font.id.replace(['/', ':'], "_");
            pack.add(
                format!("font/{safe}.json"),
                serde_json::to_vec_pretty(&serde_json::json!({"providers": providers}))?,
            );
        }
    }

    // 5. Animations ----------------------------------------------------------
    if !ir.animations.is_empty() {
        let animations: serde_json::Map<String, serde_json::Value> = ir
            .animations
            .iter()
            .map(|(id, animation)| {
                let bones: serde_json::Map<String, serde_json::Value> = animation
                    .bones
                    .iter()
                    .map(|(bone, tracks)| {
                        let mut channels = serde_json::Map::new();
                        if let Some(track) = &tracks.rotation {
                            channels.insert("rotation".into(), serde_json::json!(track.keyframes));
                        }
                        if let Some(track) = &tracks.translation {
                            channels.insert("position".into(), serde_json::json!(track.keyframes));
                        }
                        if let Some(track) = &tracks.scale {
                            channels.insert("scale".into(), serde_json::json!(track.keyframes));
                        }
                        (bone.clone(), serde_json::Value::Object(channels))
                    })
                    .collect();
                (
                    id.clone(),
                    serde_json::json!({
                        "animation_length": animation.length_seconds,
                        "loop": matches!(animation.loop_mode, crate::ir::animation::LoopMode::Loop),
                        "bones": bones,
                    }),
                )
            })
            .collect();
        pack.add(
            "animations/animations.json",
            serde_json::to_vec_pretty(
                &serde_json::json!({"format_version": "1.8.0", "animations": animations}),
            )?,
        );
    }
    if !ir.sounds.is_empty() {
        tracing::debug!(
            "{} sound definitions carried forward (Geyser stage)",
            ir.sounds.len()
        );
    }

    // 6. Language passthrough -------------------------------------------------
    for lang in ctx
        .iter()
        .filter(|f| f.path.starts_with("texts/") && f.path.ends_with(".lang"))
    {
        pack.add(lang.path.replace('\\', "/"), lang.bytes);
    }

    // 7. Pack icon ------------------------------------------------------------
    for candidate in ["pack.png", "pack_icon.png"] {
        if let Some(icon) = ctx.get(candidate) {
            pack.add("pack_icon.png", icon.bytes);
            break;
        }
    }

    Ok(pack)
}
