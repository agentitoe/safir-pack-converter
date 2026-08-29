//! Animation IR: keyframes per bone, ready for Bedrock `animations.json`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Interpolation mode between keyframes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Interpolation {
    /// Step through keyframes with no blending.
    Step,
    /// Straight-line interpolation.
    #[default]
    Linear,
    /// Smooth in/out interpolation (Bedrock `catmullrom` or Java Bezier).
    Smooth,
}

/// One channel of keyframes for one bone: time → value triples.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct KeyframeVec {
    /// (time_seconds, value) pairs, sorted ascending at construction time.
    pub keyframes: Vec<(f64, [f32; 3])>,
    /// Interpolation applied between keyframes.
    pub interpolation: Interpolation,
}

impl KeyframeVec {
    /// Build a track, sorting keyframes by time.
    #[must_use]
    pub fn new(mut keyframes: Vec<(f64, [f32; 3])>, interpolation: Interpolation) -> Self {
        keyframes.sort_by(|a, b| a.0.total_cmp(&b.0));
        Self {
            keyframes,
            interpolation,
        }
    }

    /// Remove redundant interior keyframes: an interior frame whose value lies
    /// exactly on the segment between its neighbours adds nothing under linear
    /// interpolation. Endpoints are always kept.
    #[must_use]
    pub fn simplified(self) -> Self {
        let mut out = self.clone();
        if self.interpolation != Interpolation::Linear || self.keyframes.len() < 3 {
            return out;
        }
        let frames = &self.keyframes;
        let mut keep = vec![true; frames.len()];
        for i in 1..frames.len().saturating_sub(1) {
            let prev = frames[i - 1];
            let cur = frames[i];
            let next = frames[i + 1];
            if is_collinear(prev.0, &prev.1, cur.0, &cur.1, next.0, &next.1) {
                keep[i] = false;
            }
        }
        let mut idx = 0;
        out.keyframes.retain(|_| {
            let k = keep[idx];
            idx += 1;
            k
        });
        out
    }

    /// Number of keyframes after simplification would apply (for reports).
    #[must_use]
    pub fn len(&self) -> usize {
        self.keyframes.len()
    }

    /// True when the track has no keyframes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.keyframes.is_empty()
    }

    /// Duration in seconds from first to last keyframe.
    #[must_use]
    pub fn span_seconds(&self) -> f64 {
        match (self.keyframes.first(), self.keyframes.last()) {
            (Some((a, _)), Some((b, _))) => b - a,
            _ => 0.0,
        }
    }
}

/// True when all three samples lie on one straight line in every channel,
/// meaning the middle frame adds nothing under linear interpolation.
fn is_collinear(ta: f64, va: &[f32; 3], tb: f64, vb: &[f32; 3], tc: f64, vc: &[f32; 3]) -> bool {
    const EPS: f32 = 1e-4;
    if !(tb > ta && tc > tb) {
        return false; // degenerate times are never safe to drop
    }
    (0..3).all(|axis| {
        let slope_a = (vb[axis] - va[axis]) / (tb - ta) as f32;
        let slope_b = (vc[axis] - vb[axis]) / (tc - tb) as f32;
        (slope_a - slope_b).abs() < EPS
    })
}

/// All animated channels for one bone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct BoneKeyframes {
    /// Rotation over time, degrees `[x, y, z]`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotation: Option<KeyframeVec>,
    /// Translation over time, Bedrock units.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub translation: Option<KeyframeVec>,
    /// Scale over time (Bones only; Java morphs map here too).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale: Option<KeyframeVec>,
}

impl BoneKeyframes {
    /// True when every channel is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rotation.is_none() && self.translation.is_none() && self.scale.is_none()
    }

    /// Total number of raw keyframes across channels (for stats).
    #[must_use]
    pub fn keyframe_count(&self) -> usize {
        self.rotation.as_ref().map_or(0, KeyframeVec::len)
            + self.translation.as_ref().map_or(0, KeyframeVec::len)
            + self.scale.as_ref().map_or(0, KeyframeVec::len)
    }
}

/// Whether an animation restarts when it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LoopMode {
    /// Play once.
    #[default]
    Once,
    /// Loop seamlessly.
    Loop,
    /// Hold the last frame.
    Hold,
}

/// One animation clip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct AnimationIr {
    /// Animation id (`animation.ruby.idle`).
    pub id: String,
    /// Clip length in seconds.
    pub length_seconds: f64,
    /// Loop behavior.
    pub loop_mode: LoopMode,
    /// Per-bone keyframe tracks.
    #[serde(default)]
    pub bones: BTreeMap<String, BoneKeyframes>,
    /// Origin marker.
    #[serde(default)]
    pub source: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyframes_are_sorted() {
        let track = KeyframeVec::new(
            vec![(2.0, [1.0; 3]), (0.0, [0.0; 3]), (1.0, [0.5; 3])],
            Interpolation::Linear,
        );
        assert!(track.keyframes.windows(2).all(|w| w[0].0 <= w[1].0));
        assert_eq!(track.span_seconds(), 2.0);
    }

    #[test]
    fn collinear_frames_are_reduced() {
        // Frames every 0.5s on a straight line y=t along x-axis:
        let track = KeyframeVec::new(
            vec![
                (0.0, [0.0, 0.0, 0.0]),
                (0.5, [0.5, 0.0, 0.0]),
                (1.0, [1.0, 0.0, 0.0]),
            ],
            Interpolation::Linear,
        )
        .simplified();
        assert_eq!(track.len(), 2, "middle collinear frame should drop");
    }

    #[test]
    fn endpoints_are_never_dropped() {
        let track = KeyframeVec::new(
            vec![(0.0, [0.0; 3]), (5.0, [9.0; 3])],
            Interpolation::Smooth,
        );
        assert_eq!(track.simplified().len(), 2);
    }

    #[test]
    fn smooth_tracks_are_not_simplified() {
        let track = KeyframeVec::new(
            vec![
                (0.0, [0.0, 0.0, 0.0]),
                (0.5, [0.5, 0.0, 0.0]),
                (1.0, [1.0, 0.0, 0.0]),
            ],
            Interpolation::Smooth,
        );
        assert_eq!(track.simplified().len(), 3);
    }
}
