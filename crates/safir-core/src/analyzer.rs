//! Pack Analyzer (spec sections 6 and 8).
//!
//! Analyzes a pack before conversion: which plugins generated it, how many
//! assets it carries, and whether images are decodable. Detection is
//! heuristic-by-design; every finding carries an explicit confidence so the
//! GUI can present uncertainty instead of pretending to know.

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::error::Diagnostics;
use crate::pack::PackContext;

/// How sure detection is about a plugin signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    /// Definitive marker found.
    High,
    /// Strong signature but possible false positive.
    Medium,
    /// Weak signal, surfaced mostly as information.
    Low,
}

/// A plugin detected inside the pack.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginFinding {
    /// Plugin id (`craftengine`, `bettermodels`, ...).
    pub id: String,
    /// Display name for reports.
    pub name: String,
    /// Confidence of this finding.
    pub confidence: Confidence,
    /// Evidence strings explaining why (paths that matched).
    pub evidence: Vec<String>,
}

impl PluginFinding {
    fn new(id: &str, name: &str, confidence: Confidence, evidence: Vec<String>) -> Self {
        Self {
            id: id.to_string(),
            name: name.to_string(),
            confidence,
            evidence,
        }
    }
}

/// Counted asset inventory of a pack.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct AssetCounts {
    /// PNG/JPEG files under any `textures` directory.
    pub textures: usize,
    /// JSON files under `models/**`.
    pub models: usize,
    /// Item model JSONs under `models/item/**`.
    pub item_models: usize,
    /// `.geo.json` / BlockBench-style geometry files if present.
    pub geo_models: usize,
    /// Animation JSON files under `animations/**` or entity-style paths.
    pub animations: usize,
    /// Font definition JSONs under `font/**`.
    pub fonts: usize,
    /// Expanded glyph codepoints across all bitmap font providers.
    pub glyphs: usize,
    /// Sound events declared in `sounds.json` (all namespaces).
    pub sounds: usize,
    /// OGG/Vorbis sound files shipped by the pack.
    pub sound_files: usize,
    /// GUI textures (`textures/gui/**`).
    pub guis: usize,
    /// Language files (`lang/*.json|*.lang`).
    pub languages: usize,
    /// Armor textures worn via equipment/predicates patterns detected.
    pub armor_sets: usize,
    /// Config-like YAML files not belonging to vanilla.
    pub config_files: usize,
}

/// Result of analyzing one pack.
#[derive(Debug, Default, Clone)]
pub struct AnalysisReport {
    /// Plugins detected, most confident first.
    pub plugins: Vec<PluginFinding>,
    /// Asset counts.
    pub counts: AssetCounts,
    /// Findings gathered during analysis.
    pub diagnostics: Diagnostics,
}

impl AnalysisReport {
    /// Serializes the report to pretty JSON for the CLI/GUI.
    ///
    /// # Errors
    /// Propagates serialization errors (practically unreachable for owned types).
    pub fn to_json(&self) -> serde_json::Result<String> {
        let payload = serde_json::json!({
            "plugins": self.plugins,
            "counts": self.counts,
            "warnings": self.diagnostics.warning_count(),
            "infos": self.diagnostics.info_count(),
        });
        serde_json::to_string_pretty(&payload)
    }
}

fn is_textures_png(path: &str) -> bool {
    path.contains("/textures/") && path.ends_with(".png")
}

/// Run the full analysis over a loaded pack context.
#[must_use]
pub fn analyze(ctx: &PackContext) -> AnalysisReport {
    let mut report = AnalysisReport::default();
    detect_plugins(ctx, &mut report);
    count_assets(ctx, &mut report);
    validate_textures(ctx, &mut report);
    report
        .plugins
        .sort_by_key(|p| std::cmp::Reverse(p.confidence));
    report
}

/// Heuristic plugin detection (spec section 42: never assume silently).
///
/// Every rule documents *which* marker fired. Rules are intentionally
/// path-based and side-effect free.
fn detect_plugins(ctx: &PackContext, report: &mut AnalysisReport) {
    // Vanilla resource pack: pack.mcmeta or the standard assets tree.
    if ctx.contains("pack.mcmeta") || !ctx.find_prefix("assets/minecraft/").is_empty() {
        report.plugins.push(PluginFinding::new(
            "vanilla",
            "Vanilla Resource Pack",
            Confidence::High,
            vec!["assets/minecraft/** layout".into()],
        ));
    }

    // CraftEngine ships content as `contents/<namespace>/config.yml` plus
    // `contents/<namespace>/resources/**`. Marker based on its public docs.
    let ce = ctx
        .paths()
        .into_iter()
        .filter(|p| p.starts_with("contents/"))
        .collect::<Vec<_>>();
    let ce_configs = ce.iter().filter(|p| p.ends_with("config.yml")).count();
    let ce_resources = ce.iter().filter(|p| p.contains("/resources/")).count();
    if ce_configs > 0 && ce_resources > 0 {
        report.plugins.push(PluginFinding::new(
            "craftengine",
            "CraftEngine",
            Confidence::High,
            vec![format!(
                "{ce_configs} contents/*/config.yml, {ce_resources} resources entries"
            )],
        ));
    } else if ce_configs > 0 || ce_resources > 0 {
        report.plugins.push(PluginFinding::new(
            "craftengine",
            "CraftEngine",
            Confidence::Medium,
            vec!["partial contents/ structure".into()],
        ));
        report.diagnostics.warn(
            "analyzer",
            "partial_plugin_signature",
            "Found 'contents/' entries but not the full CraftEngine layout; \
             parsing may miss resources.",
        );
    }

    // ItemsAdder generates packs holding its namespace table under
    // `contents/plugins/ItemsAdder`. Note: unknown formats are only flagged.
    if !ctx.find_prefix("contents/plugins/ItemsAdder").is_empty() {
        report.plugins.push(PluginFinding::new(
            "itemsadder",
            "ItemsAdder",
            Confidence::Medium,
            vec!["contents/plugins/ItemsAdder".into()],
        ));
    }

    // Oraxen historically keeps configs under plugins/Oraxen.
    if !ctx.find_prefix("plugins/Oraxen").is_empty()
        || !ctx.find_prefix("contents/plugins/Oraxen").is_empty()
    {
        report.plugins.push(PluginFinding::new(
            "oraxen",
            "Oraxen/Nexo",
            Confidence::Medium,
            vec!["plugins/Oraxen (or Nexo) folder".into()],
        ));
    }

    // BetterModel/ModelEngine flatten BlockBench exports into geometry jsons;
    // detect *.bbmodel leftovers or geckolib-style .geo.json at non-vanilla namespaces.
    let geo_like = ctx
        .iter()
        .filter(|f| f.path.ends_with(".geo.json") || f.path.ends_with(".bbmodel"))
        .count();
    if geo_like > 0 {
        report.plugins.push(PluginFinding::new(
            "modelengine",
            "ModelEngine/BetterModel models",
            Confidence::Medium,
            vec![format!("{geo_like} *.geo.json/.bbmodel files")],
        ));
    }

    // CustomNameplates: character-images folder or nameplates yaml markers.
    if !ctx.find_prefix("character-images").is_empty() || !ctx.find_prefix("nameplates").is_empty()
    {
        report.plugins.push(PluginFinding::new(
            "customnameplates",
            "CustomNameplates",
            Confidence::Medium,
            vec!["character-images/nameplates markers".into()],
        ));
    }

    if report.plugins.is_empty() {
        report.plugins.push(PluginFinding::new(
            "unknown",
            "Unknown/generic pack",
            Confidence::Low,
            vec!["no known plugin signatures matched".into()],
        ));
        report.diagnostics.warn(
            "analyzer",
            "unrecognized_pack_layout",
            "No plugin signature matched; falling back to generic vanilla-ish processing.",
        );
    }
}

/// Count every asset class listed in section 6 of the spec.
fn count_assets(ctx: &PackContext, report: &mut AnalysisReport) {
    let c = &mut report.counts;

    for file in ctx.iter() {
        let p = file.path.as_str();
        if is_textures_png(p) {
            c.textures += 1;
            if p.contains("/gui/") {
                c.guis += 1;
            }
        } else if p.contains("/models/") && p.ends_with(".json") {
            c.models += 1;
            if p.contains("/models/item/") {
                c.item_models += 1;
            }
        } else if p.ends_with(".geo.json") || p.ends_with(".bbmodel") {
            c.geo_models += 1;
        } else if p.contains("/animations/") && p.ends_with(".json") {
            c.animations += 1;
        } else if p.contains("/font/") && p.ends_with(".json") {
            c.fonts += 1;
            c.glyphs += count_glyph_providers(&file.bytes).unwrap_or(0);
        } else if p.ends_with("/sounds.json") {
            c.sounds += count_sound_entries(&file.bytes).unwrap_or(0);
        } else if p.ends_with(".ogg") || p.ends_with(".fsb") {
            c.sound_files += 1;
        } else if p.contains("/lang/") && (p.ends_with(".json") || p.ends_with(".lang")) {
            c.languages += 1;
        } else if p.ends_with(".yml") || p.ends_with(".yaml") {
            c.config_files += 1;
        }
    }

    // Armor sets are approximated from layer_x pattern groups (public format).
    let mut armor_paths = std::collections::HashSet::new();
    for file in ctx.iter() {
        let p = &file.path;
        if is_textures_png(p)
            && (p.contains("/models/equipment/")
                || p.contains("/entity/equipment/")
                || p.contains("/textures/models/armor/"))
        {
            armor_paths.insert(p.clone());
        }
    }
    c.armor_sets = armor_paths.len();
}

/// Expand a Java unicode range like `\u0041-\u0045` into individual hex keys.
fn expand_codepoint_range(range: &str) -> Option<Vec<String>> {
    let (a, b) = range.split_once('-')?;
    let start = u32::from_str_radix(a.trim_start_matches("\\u"), 16).ok()?;
    let end = u32::from_str_radix(b.trim_start_matches("\\u"), 16).ok()?;
    (start <= end).then(|| (start..=end).map(|c| format!("\\u{c:04X}")).collect())
}

/// Count bitmap glyph codepoints inside a raw font JSON (tolerant).
fn count_glyph_providers(bytes: &[u8]) -> Option<usize> {
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let providers = value.get("providers")?.as_array()?;
    let mut total = 0usize;
    for provider in providers {
        if let Some(chars) = provider.get("chars").and_then(serde_json::Value::as_array) {
            for entry in chars {
                if let Some(text) = entry.as_str() {
                    let expanded = expand_codepoint_range(text)
                        .map_or_else(|| text.chars().count(), |range| range.len());
                    total += expanded;
                }
            }
        }
    }
    Some(total)
}

/// Tolerant count of sound event entries.
fn count_sound_entries(bytes: &[u8]) -> Option<usize> {
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    Some(value.as_object()?.len())
}

/// Validate that all textures decode, filling width/height stats.
/// Uses rayon (spec section 27); failures become warnings, never errors.
pub fn validate_textures(ctx: &PackContext, report: &mut AnalysisReport) {
    let diags = report.diagnostics.clone();
    let tex: Vec<_> = ctx
        .iter()
        .filter(|f| f.path.ends_with(".png") || f.path.ends_with(".jpg"))
        .collect();

    let results: Vec<Option<(bool, String)>> = tex
        .par_iter()
        .map(|f| {
            let cursor = std::io::Cursor::new(&f.bytes[..]);
            match image::ImageReader::new(cursor).with_guessed_format() {
                Ok(reader) => match reader.into_dimensions() {
                    Ok((w, h)) => Some((true, format!("{} {}x{}", f.path, w, h))),
                    Err(e) => Some((false, format!("{}: {e}", f.path))),
                },
                Err(e) => Some((false, format!("{}: {e}", f.path))),
            }
        })
        .collect();
    let failures = results
        .into_iter()
        .flatten()
        .filter_map(|r| (!r.0).then_some(r.1));
    for failure in failures {
        diags.warn(
            "analyzer",
            "undecodable_texture",
            format!("Could not read image dimensions ({failure})"),
        );
    }
}
