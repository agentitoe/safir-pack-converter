//! Geyser ecosystem IR, independent from parsers and Bedrock generation.
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct GeyserMapping {
    pub java_id: String,
    pub bedrock_id: String,
    pub resource: Option<String>,
    pub metadata: Value,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct GeyserPackMetadata {
    pub pack_name: String,
    pub namespace: String,
    pub model_engine: bool,
    pub display_entity: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayEntityKind {
    Item,
    Block,
    Text,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct DisplayEntityIr {
    pub id: String,
    pub kind: Option<DisplayEntityKind>,
    pub resource: Option<String>,
    pub transform: Option<crate::ir::DisplayTransform>,
    pub metadata: Value,
}
