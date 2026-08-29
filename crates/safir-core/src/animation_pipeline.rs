//! Animation normalization, sampling and optimization.

use crate::ir::{AnimationIr, Interpolation, KeyframeVec};
use serde::{Deserialize, Serialize};

/// Animation conversion settings.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AnimationOptions {
    /// Output samples per second.
    pub fps: f64,
    /// Maximum samples retained per track.
    pub max_frames: usize,
    /// Whether redundant linear keyframes may be removed.
    pub reduce_keyframes: bool,
}

impl Default for AnimationOptions {
    fn default() -> Self {
        Self {
            fps: 20.0,
            max_frames: 240,
            reduce_keyframes: true,
        }
    }
}

/// Optimize all tracks without changing endpoints.
pub fn optimize(animation: &mut AnimationIr, options: AnimationOptions) {
    for bone in animation.bones.values_mut() {
        optimize_track(&mut bone.rotation, options);
        optimize_track(&mut bone.translation, options);
        optimize_track(&mut bone.scale, options);
    }
}

fn optimize_track(track: &mut Option<KeyframeVec>, options: AnimationOptions) {
    let Some(track) = track else { return };
    if options.reduce_keyframes && track.interpolation == Interpolation::Linear {
        let simplified = std::mem::take(track).simplified();
        *track = simplified;
    }
    if track.keyframes.len() > options.max_frames && options.max_frames >= 2 {
        let source = track.keyframes.clone();
        let start = source.first().copied().unwrap_or((0.0, [0.0; 3]));
        let end = source.last().copied().unwrap_or(start);
        let count = options.max_frames;
        track.keyframes = (0..count)
            .map(|index| {
                let ratio = index as f64 / (count - 1) as f64;
                (
                    start.0 + (end.0 - start.0) * ratio,
                    [
                        start.1[0] + (end.1[0] - start.1[0]) * ratio as f32,
                        start.1[1] + (end.1[1] - start.1[1]) * ratio as f32,
                        start.1[2] + (end.1[2] - start.1[2]) * ratio as f32,
                    ],
                )
            })
            .collect();
    }
}

/// Sample a track at a fixed FPS, preserving its final time.
#[must_use]
pub fn sample_track(track: &KeyframeVec, options: AnimationOptions) -> KeyframeVec {
    if track.keyframes.len() < 2 || options.fps <= 0.0 {
        return track.clone();
    }
    let start = track.keyframes[0].0;
    let end = track.keyframes.last().map(|frame| frame.0).unwrap_or(start);
    let count = ((end - start) * options.fps).ceil() as usize + 1;
    let count = count.min(options.max_frames.max(2));
    let mut sampled = Vec::with_capacity(count);
    for index in 0..count {
        let time = if count == 1 {
            start
        } else {
            start + (end - start) * index as f64 / (count - 1) as f64
        };
        sampled.push((time, interpolate(track, time)));
    }
    KeyframeVec::new(sampled, Interpolation::Linear)
}

fn interpolate(track: &KeyframeVec, time: f64) -> [f32; 3] {
    if time <= track.keyframes[0].0 {
        return track.keyframes[0].1;
    }
    for pair in track.keyframes.windows(2) {
        let (left_time, left) = pair[0];
        let (right_time, right) = pair[1];
        if time <= right_time {
            let ratio = ((time - left_time) / (right_time - left_time)).clamp(0.0, 1.0) as f32;
            let ratio = match track.interpolation {
                Interpolation::Step => 0.0,
                Interpolation::Smooth => smoothstep(ratio),
                Interpolation::Linear => ratio,
            };
            return [
                left[0] + (right[0] - left[0]) * ratio,
                left[1] + (right[1] - left[1]) * ratio,
                left[2] + (right[2] - left[2]) * ratio,
            ];
        }
    }
    track
        .keyframes
        .last()
        .map(|frame| frame.1)
        .unwrap_or([0.0; 3])
}

fn smoothstep(value: f32) -> f32 {
    value * value * (3.0 - 2.0 * value)
}

/// Normalize an animation's duration to a non-negative value.
#[must_use]
pub fn normalized_duration(animation: &AnimationIr) -> f64 {
    animation.length_seconds.max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::BoneKeyframes;

    #[test]
    fn sampling_preserves_endpoints() {
        let track = KeyframeVec::new(
            vec![(0.0, [0.0, 0.0, 0.0]), (1.0, [10.0, 0.0, 0.0])],
            Interpolation::Linear,
        );
        let sampled = sample_track(
            &track,
            AnimationOptions {
                fps: 4.0,
                ..Default::default()
            },
        );
        assert_eq!(sampled.keyframes.first().unwrap().1, [0.0, 0.0, 0.0]);
        assert_eq!(sampled.keyframes.last().unwrap().1, [10.0, 0.0, 0.0]);
    }

    #[test]
    fn max_frames_is_respected() {
        let track = KeyframeVec::new(
            (0..20).map(|n| (n as f64, [n as f32, 0.0, 0.0])).collect(),
            Interpolation::Linear,
        );
        let mut animation = AnimationIr::default();
        animation.bones.insert(
            "root".into(),
            BoneKeyframes {
                rotation: Some(track),
                ..Default::default()
            },
        );
        optimize(
            &mut animation,
            AnimationOptions {
                max_frames: 4,
                reduce_keyframes: false,
                ..Default::default()
            },
        );
        assert_eq!(
            animation.bones["root"]
                .rotation
                .as_ref()
                .unwrap()
                .keyframes
                .len(),
            4
        );
    }
}
