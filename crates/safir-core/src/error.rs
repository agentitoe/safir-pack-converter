//! Structured error type and the diagnostics system.
//!
//! Two concepts are deliberately split:
//!
//! * [`SafirError`] — an operation failed and the caller must decide what
//!   to do (abort, retry, report). These are exceptional situations: I/O
//!   failure, malformed ZIP, invalid manifest.
//! * [`Diagnostics`] — *non fatal* findings collected during a conversion
//!   (unsupported features, unknown formats, skipped assets). One bad asset
//!   must never abort the whole conversion (spec section 23).

use std::fmt;

/// Top-level error type for the whole engine.
pub type Result<T> = std::result::Result<T, SafirError>;

#[derive(Debug, thiserror::Error)]
pub enum SafirError {
    /// The input pack does not exist or cannot be read.
    #[error("input pack is not readable: {0}")]
    InputNotReadable(String),
    /// The archive could not be opened as a ZIP file.
    #[error("not a valid zip archive: {0}")]
    InvalidZip(String),
    /// An input/output operation failed.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// A ZIP operation failed.
    #[error("ZIP error: {0}")]
    Zip(#[from] zip::result::ZipError),
    /// Serialization failed.
    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),
    /// A file inside the pack could not be decoded.
    #[error("failed to decode {path}: {reason}")]
    Decode {
        /// Path of the file inside the pack, using `/` separators.
        path: String,
        /// Human readable explanation.
        reason: String,
    },
    /// A JSON/YAML value has an unexpected shape.
    #[error("invalid structure in {path}: {reason}")]
    InvalidStructure {
        /// Path of the file inside the pack.
        path: String,
        /// Human readable explanation.
        reason: String,
    },
    /// The generated pack failed structural validation.
    #[error("validation failed with {errors} error(s) and {warnings} warning(s)")]
    ValidationFailed {
        /// Number of validation errors.
        errors: usize,
        /// Number of validation warnings.
        warnings: usize,
    },
    /// A feature that the current pipeline cannot handle.
    #[error("unsupported feature: {0}")]
    UnsupportedFeature(String),
    /// Catch-all with context, for rare unexpected conditions.
    #[error("{context}: {source:?}")]
    Other {
        /// What the engine was trying to do.
        context: String,
        /// Underlying I/O cause, if any.
        source: Option<std::io::Error>,
    },
}

impl SafirError {
    /// Convenience constructor for [`SafirError::Other`] without a cause.
    pub fn other(context: impl Into<String>) -> Self {
        Self::Other {
            context: context.into(),
            source: None,
        }
    }
}

/// Severity of a non fatal finding.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Something could not be converted exactly; output may differ.
    Warning,
    /// Purely informational note (a plugin was detected, a heuristic fired).
    Info,
}

/// A single non fatal finding produced anywhere in the pipeline.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Diagnostic {
    /// How severe the finding is.
    pub severity: Severity,
    /// Pipeline stage that produced the finding (`analyzer`, `craftengine`, ...).
    pub stage: String,
    /// Short machine-friendly code, e.g. `unknown_parent_model`.
    pub code: String,
    /// Human readable message, safe to show in the GUI.
    pub message: String,
    /// Optional pack-relative path of the asset this finding refers to.
    pub asset: Option<String>,
}

impl Diagnostic {
    /// Create a warning diagnostic.
    pub fn warning(stage: &str, code: &str, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Warning,
            stage: stage.to_string(),
            code: code.to_string(),
            message: message.into(),
            asset: None,
        }
    }

    /// Create an info diagnostic.
    pub fn info(stage: &str, code: &str, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Info,
            stage: stage.to_string(),
            code: code.to_string(),
            message: message.into(),
            asset: None,
        }
    }

    /// Attach the asset path this diagnostic refers to.
    #[must_use]
    pub fn with_asset(mut self, asset: impl Into<String>) -> Self {
        self.asset = Some(asset.into());
        self
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.severity {
            Severity::Warning => write!(f, "WARNING [{}] {}", self.stage, self.message),
            Severity::Info => write!(f, "INFO [{}] {}", self.stage, self.message),
        }
    }
}

/// Thread-safe collector for non fatal findings (spec section 23).
///
/// Shared across rayon workers; order of insertion is preserved per collector
/// because findings are pushed under a mutex.
#[derive(Debug, Default, Clone)]
pub struct Diagnostics {
    inner: std::sync::Arc<std::sync::Mutex<Vec<Diagnostic>>>,
}

impl Diagnostics {
    /// Create an empty collector.
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a finding.
    pub fn push(&self, diagnostic: Diagnostic) {
        let severity = diagnostic.severity;
        let code = diagnostic.code.clone();
        let message = diagnostic.message.clone();
        let stage = diagnostic.stage.clone();
        if let Ok(mut guard) = self.inner.lock() {
            guard.push(diagnostic);
        }
        // Mirror into tracing so `--verbose` and conversion.log pick it up.
        match severity {
            Severity::Warning => tracing::warn!(stage = %stage, code = %code, "{message}"),
            Severity::Info => tracing::info!(stage = %stage, code = %code, "{message}"),
        }
    }

    /// Record a warning with the given code and message.
    pub fn warn(&self, stage: &str, code: &str, message: impl Into<String>) {
        self.push(Diagnostic::warning(stage, code, message));
    }

    /// Record an informational note.
    pub fn info(&self, stage: &str, code: &str, message: impl Into<String>) {
        self.push(Diagnostic::info(stage, code, message));
    }

    /// All findings in insertion order.
    #[must_use]
    pub fn list(&self) -> Vec<Diagnostic> {
        self.inner.lock().map(|g| g.clone()).unwrap_or_default()
    }

    /// Number of warnings recorded so far.
    #[must_use]
    pub fn warning_count(&self) -> usize {
        self.count(Severity::Warning)
    }

    /// Number of informational findings recorded so far.
    #[must_use]
    pub fn info_count(&self) -> usize {
        self.count(Severity::Info)
    }

    fn count(&self, severity: Severity) -> usize {
        self.inner
            .lock()
            .map(|g| g.iter().filter(|d| d.severity == severity).count())
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_collect_in_order() {
        let d = Diagnostics::new();
        d.warn("analyzer", "a", "first");
        d.info("analyzer", "b", "second");
        let list = d.list();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].severity, Severity::Warning);
        assert_eq!(list[1].severity, Severity::Info);
        assert_eq!(d.warning_count(), 1);
        assert_eq!(d.info_count(), 1);
    }

    #[test]
    fn error_display_is_human_readable() {
        let e = SafirError::Decode {
            path: "assets/minecraft/models/item/x.json".into(),
            reason: "unexpected token".into(),
        };
        assert!(
            e.to_string()
                .contains("assets/minecraft/models/item/x.json")
        );
    }
}
