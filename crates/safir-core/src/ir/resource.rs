//! Generic resource nodes used by tolerant plugin adapters.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A block definition normalized from a plugin resource.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct BlockIr {
    pub id: String,
    pub base_vanilla_block: Option<String>,
    pub model_id: Option<String>,
    pub source: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub metadata: Value,
}

/// A furniture definition normalized from a plugin resource.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct FurnitureIr {
    pub id: String,
    pub model_id: Option<String>,
    pub base_vanilla_entity: Option<String>,
    pub source: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub metadata: Value,
}

/// An unsupported but preserved plugin definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct UnknownResourceIr {
    pub id: String,
    pub path: String,
    pub source: String,
    pub value: Value,
}

/// Source metadata attached to an IR resource without coupling the IR to a plugin schema.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ResourceMetadata {
    pub source_path: String,
    pub source_kind: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub value: Value,
}
