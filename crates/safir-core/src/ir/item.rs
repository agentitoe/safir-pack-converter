//! Item IR: what becomes Bedrock attachables / texture definitions.

use serde::{Deserialize, Serialize};

/// One predicate range mapping (`custom_model_data` or override condition).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ItemOverride {
    /// Predicate property (`custom_model_data` in modern versions).
    pub predicate: String,
    /// Numeric value(s) bounding this override.
    pub value: f64,
    /// Model id selected when the predicate matches.
    pub model_id: String,
}

/// Custom item definition derived from any source adapter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ItemIr {
    /// Item id (`minecraft:ruby_sword`, `ce:my_gun`).
    pub id: String,
    /// Vanilla item used as the client-side base in Java.
    pub base_vanilla_item: String,
    /// Display-model for the item (usually `item/generated` or parent chain).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    /// Sorted predicate overrides derived from the source config.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overrides: Vec<ItemOverride>,
    /// Where it came from.
    #[serde(default)]
    pub source: String,
}
