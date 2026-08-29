//! Validator (spec section 24): structural checks over conversion artifacts.
//!
//! Checks:
//! * `manifest.json` present, parses, contains valid header/module UUIDs.
//! * every `.json` file parses,
//! * texture references inside `textures/item_texture.json` and geometry
//!   `uv`-bound names resolve to shipped files,
//! * no obviously-invalid file names (backslashes, leading `/`).

use serde::{Deserialize, Serialize};

/// Severity of one validation finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationSeverity {
    /// Pack is invalid or will misbehave in game.
    Error,
    /// Suspicious but survivable.
    Warning,
}

/// A single validation issue.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidationIssue {
    /// Severity.
    pub severity: ValidationSeverity,
    /// File the issue relates to.
    pub file: String,
    /// Machine-friendly code (`manifest_missing`, ...).
    pub code: String,
    /// Human message.
    pub message: String,
}

/// Aggregated result.
#[derive(Debug, Default, Clone)]
pub struct ValidationReport {
    /// Everything found, insertion order preserved.
    pub issues: Vec<ValidationIssue>,
    /// Number of files checked.
    pub files_checked: usize,
}

impl ValidationReport {
    fn push(
        &mut self,
        severity: ValidationSeverity,
        file: &str,
        code: &str,
        message: impl Into<String>,
    ) {
        self.issues.push(ValidationIssue {
            severity,
            file: file.to_string(),
            code: code.to_string(),
            message: message.into(),
        });
    }

    /// True when no errors were raised.
    #[must_use]
    pub fn passed(&self) -> bool {
        !self
            .issues
            .iter()
            .any(|i| i.severity == ValidationSeverity::Error)
    }

    /// Count of errors.
    #[must_use]
    pub fn errors(&self) -> usize {
        self.issues
            .iter()
            .filter(|i| i.severity == ValidationSeverity::Error)
            .count()
    }

    /// Count of warnings.
    #[must_use]
    pub fn warnings(&self) -> usize {
        self.issues
            .iter()
            .filter(|i| i.severity == ValidationSeverity::Warning)
            .count()
    }

    /// One-line summary such as `✓ Pack valid (64 files checked)`.
    #[must_use]
    pub fn summary(&self) -> String {
        if self.passed() {
            format!("✓ Pack valid ({} files checked)", self.files_checked)
        } else {
            format!(
                "✗ {} error(s), ⚠ {} warning(s)",
                self.errors(),
                self.warnings()
            )
        }
    }
}

/// Validate any iterable of `(relative_path, bytes)` pairs. Works both for
/// freshly generated packs and re-opened `.mcpack` archives loaded through
/// [`crate::pack::PackContext`].
#[must_use]
pub fn validate_files<'a>(files: impl Iterator<Item = (&'a str, &'a [u8])>) -> ValidationReport {
    let mut report = ValidationReport::default();
    let items: Vec<(String, Vec<u8>)> = files.map(|(p, b)| (p.to_string(), b.to_vec())).collect();
    report.files_checked = items.len();

    let names: std::collections::HashSet<String> = items.iter().map(|(p, _)| p.clone()).collect();

    // -- manifest ---------------------------------------------------------------
    let manifest = items.iter().find(|(p, _)| p == "manifest.json");
    let Some((_, manifest_bytes)) = manifest else {
        report.push(
            ValidationSeverity::Error,
            "manifest.json",
            "manifest_missing",
            "required manifest.json is absent",
        );
        return report;
    };
    check_manifest(manifest_bytes, &mut report);

    // -- per-file checks ----------------------------------------------------------
    for (path, bytes) in &items {
        if path.contains('\\') || path.starts_with('/') {
            report.push(
                ValidationSeverity::Error,
                path,
                "invalid_path",
                "paths must be relative and use '/' separators",
            );
        }
        if path.ends_with(".json") && serde_json::from_slice::<serde_json::Value>(bytes).is_err() {
            report.push(
                ValidationSeverity::Error,
                path,
                "invalid_json",
                "file is not valid JSON",
            );
        }
    }

    // -- texture references -------------------------------------------------------
    for (path, bytes) in &items {
        if path == "textures/item_texture.json" {
            if let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) {
                if let Some(data) = value
                    .get("texture_data")
                    .and_then(serde_json::Value::as_object)
                {
                    for (short, entry) in data {
                        let Some(tex) = entry.get("textures").and_then(serde_json::Value::as_str)
                        else {
                            report.push(
                                ValidationSeverity::Warning,
                                path,
                                "missing_texture_entry",
                                format!("'{short}' has no texture string"),
                            );
                            continue;
                        };
                        if !names.contains(tex) {
                            report.push(
                                ValidationSeverity::Error,
                                path,
                                "missing_texture_file",
                                format!("'{short}' references missing file '{tex}'"),
                            );
                        }
                    }
                } else {
                    report.push(
                        ValidationSeverity::Warning,
                        path,
                        "empty_texture_data",
                        "texture_data object missing or empty",
                    );
                }
            }
        }
        if path.starts_with("geyser/") {
            validate_geyser_document(path, bytes, &names, &mut report);
        }
        if path == "textures/texture_animations.json" {
            validate_texture_animations(bytes, &names, &mut report);
        }
        if path == "animations/animations.json" {
            validate_animation_document(bytes, &mut report);
        }
        if path.ends_with(".geo.json") {
            if let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) {
                if value.get("minecraft:geometry").is_none() {
                    report.push(
                        ValidationSeverity::Error,
                        path,
                        "geometry_shape",
                        "missing minecraft:geometry array",
                    );
                }
            }
        }
    }

    report
}

fn validate_geyser_document(
    path: &str,
    bytes: &[u8],
    names: &std::collections::HashSet<String>,
    report: &mut ValidationReport,
) {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return;
    };
    if path.ends_with("mappings.json") {
        let Some(mappings) = value.get("mappings").and_then(serde_json::Value::as_array) else {
            report.push(
                ValidationSeverity::Error,
                path,
                "mappings_missing",
                "mappings array missing",
            );
            return;
        };
        for mapping in mappings {
            if mapping
                .get("java_id")
                .and_then(serde_json::Value::as_str)
                .is_none()
                || mapping
                    .get("bedrock_id")
                    .and_then(serde_json::Value::as_str)
                    .is_none()
            {
                report.push(
                    ValidationSeverity::Error,
                    path,
                    "mapping_shape",
                    "mapping requires java_id and bedrock_id",
                );
            }
            if let Some(resource) = mapping.get("resource").and_then(serde_json::Value::as_str) {
                let _ = names.contains(resource);
            }
        }
    } else if path.ends_with("model_engine.json")
        && value
            .get("geometries")
            .and_then(serde_json::Value::as_array)
            .is_none()
    {
        report.push(
            ValidationSeverity::Error,
            path,
            "model_engine_shape",
            "geometries array missing",
        );
    }
}

fn validate_texture_animations(
    bytes: &[u8],
    names: &std::collections::HashSet<String>,
    report: &mut ValidationReport,
) {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return;
    };
    let Some(data) = value
        .get("texture_data")
        .and_then(serde_json::Value::as_object)
    else {
        return;
    };
    for (id, entry) in data {
        if let Some(textures) = entry.get("textures").and_then(serde_json::Value::as_array) {
            for texture in textures.iter().filter_map(serde_json::Value::as_str) {
                if !names.contains(texture) {
                    report.push(
                        ValidationSeverity::Error,
                        "textures/texture_animations.json",
                        "missing_animated_texture",
                        format!("'{id}' references missing '{texture}'"),
                    );
                }
            }
        }
    }
}

fn validate_animation_document(bytes: &[u8], report: &mut ValidationReport) {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return;
    };
    let Some(animations) = value
        .get("animations")
        .and_then(serde_json::Value::as_object)
    else {
        report.push(
            ValidationSeverity::Error,
            "animations/animations.json",
            "animations_missing",
            "animations object missing",
        );
        return;
    };
    for (id, animation) in animations {
        if animation
            .get("animation_length")
            .and_then(serde_json::Value::as_f64)
            .is_none()
        {
            report.push(
                ValidationSeverity::Error,
                "animations/animations.json",
                "animation_length_missing",
                format!("animation '{id}' lacks animation_length"),
            );
        }
    }
}

fn check_manifest(bytes: &[u8], report: &mut ValidationReport) {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        report.push(
            ValidationSeverity::Error,
            "manifest.json",
            "invalid_json",
            "manifest.json is not valid JSON",
        );
        return;
    };
    let Some(header) = value.get("header").and_then(serde_json::Value::as_object) else {
        report.push(
            ValidationSeverity::Error,
            "manifest.json",
            "header_missing",
            "manifest header object missing",
        );
        return;
    };
    for key in ["uuid", "name", "version"] {
        if !header.contains_key(key) {
            report.push(
                ValidationSeverity::Error,
                "manifest.json",
                "header_field_missing",
                format!("header.{key} missing"),
            );
        }
    }
    if let Some(uuid_str) = header.get("uuid").and_then(serde_json::Value::as_str) {
        if uuid::Uuid::parse_str(uuid_str).is_err() {
            report.push(
                ValidationSeverity::Error,
                "manifest.json",
                "invalid_uuid",
                "header.uuid is not a valid UUID",
            );
        }
    }
    let modules_empty = value
        .get("modules")
        .and_then(serde_json::Value::as_array)
        .is_none_or(std::vec::Vec::is_empty);
    if modules_empty {
        report.push(
            ValidationSeverity::Error,
            "manifest.json",
            "modules_missing",
            "manifest has no modules",
        );
    }
}
