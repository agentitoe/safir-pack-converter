//! Offline Geyser ecosystem resource generation.
use crate::error::Result;
use crate::ir::SafirIr;
use crate::pack::PackContext;
use serde_json::json;

#[derive(Debug, Default)]
pub struct GeyserResources {
    pub files: Vec<(String, Vec<u8>)>,
}
impl GeyserResources {
    fn add(&mut self, path: impl Into<String>, value: serde_json::Value) -> Result<()> {
        self.files
            .push((path.into(), serde_json::to_vec_pretty(&value)?));
        Ok(())
    }
}

/// Generate mappings for every resource which has a stable Java identity.
pub fn generate(ir: &SafirIr, _ctx: &PackContext) -> Result<GeyserResources> {
    let mut out = GeyserResources::default();
    let mut mappings = Vec::new();
    for id in ir.items.keys() {
        mappings.push(json!({"java_id":id,"bedrock_id":format!("safir:{id}"),"resource":ir.items[id].model_id,"metadata":{"kind":"item"}}));
    }
    for id in ir.blocks.keys() {
        mappings.push(json!({"java_id":id,"bedrock_id":format!("safir:{id}"),"resource":ir.blocks[id].model_id,"metadata":{"kind":"block"}}));
    }
    for id in ir.furniture.keys() {
        mappings.push(json!({"java_id":id,"bedrock_id":format!("safir:{id}"),"resource":ir.furniture[id].model_id,"metadata":{"kind":"furniture"}}));
    }
    for id in ir.geometries.keys() {
        mappings.push(json!({"java_id":id,"bedrock_id":format!("safir:{id}"),"resource":id,"metadata":{"kind":"geometry"}}));
    }
    out.add(
        "geyser/mappings.json",
        json!({"format_version":1,"mappings":mappings}),
    )?;
    let entities:Vec<_>=ir.display_entities.values().map(|e|json!({"id":e.id,"kind":e.kind,"resource":e.resource,"transform":e.transform,"metadata":e.metadata})).collect();
    out.add(
        "geyser/display_entities.json",
        json!({"format_version":1,"entities":entities}),
    )?;
    out.add("geyser/model_engine.json",json!({"format_version":1,"geometries":ir.geometries.keys().collect::<Vec<_>>(),"animations":ir.animations.keys().collect::<Vec<_>>()}))?;
    out.add("geyser/metadata.json",json!({"format_version":1,"model_engine":!ir.geometries.is_empty(),"display_entities":!entities.is_empty(),"mapping_count":mappings.len()}))?;
    Ok(out)
}
