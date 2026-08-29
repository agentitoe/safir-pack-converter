//! Safe and profile-driven generated pack optimizer.
use crate::bedrock::GeneratedPack;
use crate::engine::QualityProfile;
use std::collections::HashSet;

#[derive(Debug, Default, Clone, Copy)]
pub struct OptimizationStats {
    pub before_bytes: usize,
    pub after_bytes: usize,
    pub removed_files: usize,
}

pub fn optimize_with_stats(
    mut pack: GeneratedPack,
    level: QualityProfile,
) -> (GeneratedPack, OptimizationStats) {
    let before = pack.files.iter().map(|(_, b)| b.len()).sum();
    let original = pack.files.len();
    if level != QualityProfile::None {
        pack = dedupe_identical_files(pack)
    }
    if matches!(level, QualityProfile::Balanced | QualityProfile::Aggressive) {
        compact_json(&mut pack)
    }
    let after = pack.files.iter().map(|(_, b)| b.len()).sum();
    let removed_files = original.saturating_sub(pack.files.len());
    (
        pack,
        OptimizationStats {
            before_bytes: before,
            after_bytes: after,
            removed_files,
        },
    )
}
#[must_use]
pub fn optimize(pack: GeneratedPack, level: QualityProfile) -> GeneratedPack {
    optimize_with_stats(pack, level).0
}
fn dedupe_identical_files(mut pack: GeneratedPack) -> GeneratedPack {
    let mut seen = HashSet::new();
    let mut kept = Vec::with_capacity(pack.files.len());
    for (path, bytes) in pack.files.drain(..) {
        let key = crate::util::sha256_hex(&bytes);
        if !path.starts_with("textures/") && !seen.insert((path.clone(), key)) {
            continue;
        }
        kept.push((path, bytes))
    }
    pack.files = kept;
    pack
}
fn compact_json(pack: &mut GeneratedPack) {
    for (path, bytes) in &mut pack.files {
        if path.ends_with(".json") {
            if let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) {
                if let Ok(compact) = serde_json::to_vec(&value) {
                    *bytes = compact
                }
            }
        }
    }
}
