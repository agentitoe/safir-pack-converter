//! Detection-only adapters for plugins scheduled for later phases
//! (CraftEngine = Phase 4, BetterModels = 5, CustomNameplates = 6, others = 10).
//!
//! They prove the adapter pipeline works end-to-end: signatures fire on real
//! folder layouts and parsing gracefully reports "reserved for phase N"
//! instead of pretending to succeed.

use safir_core::analyzer::{Confidence, PluginFinding};
use safir_core::engine::{ParseOutput, ResourcePackAdapter};
use safir_core::error::SafirError;
use safir_core::pack::PackContext;

/// Shared detect implementation keyed by simple path signatures.
fn detect_by_markers(ctx: &PackContext, id: &str, name: &str, markers: &[&str]) -> PluginFinding {
    let hits: Vec<String> = markers
        .iter()
        .flat_map(|marker| ctx.find_prefix(marker).into_iter().take(1).map(|f| f.path))
        .collect();
    let confidence = if hits.is_empty() {
        // No signal: adapter reports absence instead of guessing.
        Confidence::Low
    } else {
        Confidence::Medium
    };
    PluginFinding {
        id: id.into(),
        name: name.into(),
        confidence,
        evidence: hits.first().cloned().into_iter().collect(),
    }
}

macro_rules! stub_adapter {
    ($struct_name:ident, $id:literal, $name:literal, $phase:expr, [$($marker:literal),* $(,)?]) => {
        #[doc = concat!($name, " adapter — detection only until Phase ", stringify!($phase), ".")]
        #[derive(Debug, Default)]
        pub struct $struct_name;

        impl ResourcePackAdapter for $struct_name {
            fn id(&self) -> &'static str {
                $id
            }

            fn name(&self) -> &'static str {
                $name
            }

            fn detect(&self, ctx: &PackContext) -> PluginFinding {
                detect_by_markers(ctx, $id, $name, &[$($marker),*])
            }

            fn parse(&self, _ctx: &PackContext) -> safir_core::error::Result<ParseOutput> {
                Err(SafirError::UnsupportedFeature(format!(
                    "{} parsing is reserved for Phase {}",
                    $name, $phase
                )))
            }
        }
    };
}

stub_adapter!(
    ModelEngineAdapter,
    "modelengine",
    "ModelEngine",
    10,
    ["models/entity-engine", "pre-made-models"]
);
stub_adapter!(
    NexoAdapter,
    "nexo",
    "Nexo",
    10,
    ["contents/plugins/Nexo", "plugins/Nexo"]
);
stub_adapter!(
    ItemsAdderAdapter,
    "itemsadder",
    "ItemsAdder",
    10,
    ["contents/plugins/ItemsAdder"]
);
stub_adapter!(
    OraxenAdapter,
    "oraxen",
    "Oraxen",
    10,
    ["plugins/Oraxen", "contents/plugins/Oraxen"]
);
stub_adapter!(EcoItemsAdapter, "ecoitems", "EcoItems", 10, ["eco/items"]);
