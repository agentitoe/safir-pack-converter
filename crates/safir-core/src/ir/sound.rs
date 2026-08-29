//! Sound IR.

use serde::{Deserialize, Serialize};

/// A sound definition from `sounds.json` / plugin configs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SoundIr {
    /// Sound event id (`custom.ruby_ping`).
    pub id: String,
    /// Candidate file references, without extension (Java convention).
    pub files: Vec<String>,
    /// Whether the sound streams instead of being preloaded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<bool>,
    /// Category (`master`, `music`, ...).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Where it came from.
    #[serde(default)]
    pub source: String,
}
