//! Adapter implementations (spec section 19).
//!
//! Every integration lives behind [`safir_core::engine::ResourcePackAdapter`].
//! The registry returned by [`default_registry`] lists specialized adapters
//! first and keeps the [`vanilla`] fallback last so unmatched files still get
//! a chance at conversion.

pub mod bettermodels;
pub mod craftengine;
pub mod customnameplates;
pub mod secondary;
pub mod stubs;
pub mod vanilla;

use safir_core::engine::ResourcePackAdapter;

/// All known adapters in fixed priority order (specialized ones first).
#[must_use]
pub fn default_registry() -> Vec<Box<dyn ResourcePackAdapter>> {
    vec![
        Box::new(craftengine::CraftEngineAdapter),
        Box::new(bettermodels::BetterModelsAdapter),
        Box::new(customnameplates::CustomNameplatesAdapter),
        Box::new(secondary::MODELENGINE),
        Box::new(secondary::NEXO),
        Box::new(secondary::ITEMSADDER),
        Box::new(secondary::ORAXEN),
        Box::new(secondary::ECOITEMS),
        Box::new(vanilla::VanillaAdapter),
    ]
}
