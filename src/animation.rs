//! Shared animation data model and deterministic keyframe evaluator.
//!
//! The editor preview and desktop player will both call this module. Keeping
//! timeline evaluation independent from egui and D3D11 makes playback results
//! deterministic and keeps the normal player free of editor UI initialization.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

const CURRENT_VERSION: u32 = 1;
const MAX_DURATION_MS: u64 = 86_400_000;
const MIN_SCALE: f32 = 0.02;
const MAX_SCALE: f32 = 8.0;

/// Timeline behavior after the final frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LoopMode {
    /// Stop at the final frame.
    Once,
    /// Restart from time zero.
    #[default]
    Loop,
    /// Play forward, then backward, repeatedly.
    PingPong,
}

/// How a keyframe transitions toward the next keyframe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Interpolation {
    /// Constant value until the next keyframe.
    Step,
    /// Constant-speed interpolation.
    #[default]
    Linear,
    /// Smoothstep interpolation with eased ends.
    EaseInOut,
}

/// Values changed by a keyframe. An absent value means that property is not keyed here.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeyframeValues {
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub scale: Option<f32>,
    /// Opacity in the inclusive range 0.0..=1.0.
    pub opacity: Option<f32>,
    pub rotation_deg: Option<f32>,
    pub visible: Option<bool>,
}

/// A point on a layer's animation track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Keyframe {
    /// Position on the timeline, in milliseconds.
    pub time_ms: u64,
    /// Interpolation used from this keyframe to the next keyframe.
    #[serde(default)]
    pub interpolation: Interpolation,
    pub values: KeyframeValues,
}

/// Animation data for one stable layer identifier.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerTrack {
    pub layer_id: String,
    #[serde(default)]
    pub keyframes: Vec<Keyframe>,
}

/// Versioned animation project stored separately from the image-layer manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AnimationDocument {
    pub version: u32,
    /// Total timeline length in milliseconds.
    pub duration_ms: u64,
    /// Suggested preview/playback frame rate.
    pub fps: u32,
    pub loop_mode: LoopMode,
    pub tracks: Vec<LayerTrack>,
}

impl Default for AnimationDocument {
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            duration_ms: 10_000,
            fps: 30,
            loop_mode: LoopMode::Loop,
            tracks: Vec::new(),
        }
    }
}

/// Current layer properties before animation is applied.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayerState {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    pub opacity: f32,
    pub rotation_deg: f32,
    pub visible: bool,
}

impl Default for LayerState {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            scale: 1.0,
            opacity: 1.0,
            rotation_deg: 0.0,
            visible: true,
        }
    }
}

impl AnimationDocument {
    /// Validate the document before it is loaded or saved.
    pub fn validate(&self) -> Result<(), String> {
        if self.version != CURRENT_VERSION {
            return Err(format!(
                "不支持的动画文件版本：{}（当前支持 {}）",
                self.version, CURRENT_VERSION
            ));
        }
        if !(1..=MAX_DURATION_MS).contains(&self.duration_ms) {
            return Err("动画时长必须在 1 毫秒到 24 小时之间。".to_string());
        }
        if !(1..=120).contains(&self.fps) {
            return Err("动画帧率必须在 1 到 120 FPS 之间。".to_string());
        }

        let mut layer_ids = HashSet::new();
        for track in &self.tracks {
            if track.layer_id.trim().is_empty() {
                return Err("动画轨道缺少图层 ID。".to_string());
            }
            if !layer_ids.insert(track.layer_id.as_str()) {
                return Err(format!("动画文件中存在重复图层轨道：{}", track.layer_id));
            }

            let mut previous_time = None;
            for keyframe in &track.keyframes {
                if keyframe.time_ms > self.duration_ms {
                    return Err(format!(
                        "图层 {} 的关键帧超出动画时长。",
                        track.layer_id
                    ));
                }
                if previous_time.is_some_and(|time| keyframe.time_ms <= time) {
                    return Err(format!(
                        "图层 {} 的关键帧必须按时间严格递增且不能重复。",
                        track.layer_id
                    ));
                }
                previous_time = Some(keyframe.time_ms);
                validate_values(&track.layer_id, &keyframe.values)?;
            }
        }
        Ok(())
    }

    pub fn from_json(json: &str) -> Result<Self, String> {
        let document: Self =
            serde_json::from_str(json).map_err(|error| format!("动画文件解析失败：{error}"))?;
        document.validate()?;
        Ok(document)
    }

    pub fn to_json(&self) -> Result<String, String> {
        self.validate()?;
        serde_json::to_string_pretty(self)
            .map_err(|error| format!("动画文件序列化失败：{error}"))
    }

    /// Convert elapsed wall-clock time into a timeline position.
    pub fn timeline_time(&self, elapsed_ms: u64) -> u64 {
        if self.duration_ms == 0 {
            return 0;
        }
        match self.loop_mode {
            LoopMode::Once => elapsed_ms.min(self.duration_ms),
            LoopMode::Loop => elapsed_ms % self.duration_ms,
            LoopMode::PingPong => {
                let period = self.duration_ms.saturating_mul(2);
                if period == 0 {
                    return 0;
                }
                let position = elapsed_ms % period;
                if position <= self.duration_ms {
                    position
                } else {
                    period - position
                }
            }
        }
    }

    pub fn track(&self, layer_id: &str) -> Option<&LayerTrack> {
        self.tracks.iter().find(|track| track.layer_id == layer_id)
    }

    /// Evaluate a layer using this document's loop mode and elapsed playback time.
    pub fn evaluate_layer(
        &self,
        layer_id: &str,
        elapsed_ms: u64,
        base: LayerState,
    ) -> LayerState {
        let timeline_time = self.timeline_time(elapsed_ms);
        self.track(layer_id)
            .map_or(base, |track| evaluate_track(track, timeline_time, base))
    }
}

fn validate_values(layer_id: &str, values: &KeyframeValues) -> Result<(), String> {
    let finite = [
        ("x", values.x),
        ("y", values.y),
        ("scale", values.scale),
        ("opacity", values.opacity),
        ("rotation_deg", values.rotation_deg),
    ];
    for (name, value) in finite {
        if value.is_some_and(|number| !number.is_finite()) {
            return Err(format!("图层 {layer_id} 的 {name} 必须是有限数值。"));
        }
    }
    if values.scale.is_some_and(|scale| !(MIN_SCALE..=MAX_SCALE).contains(&scale)) {
        return Err(format!(
            "图层 {layer_id} 的缩放比例必须在 {MIN_SCALE} 到 {MAX_SCALE} 之间。"
        ));
    }
    if values.opacity.is_some_and(|opacity| !(0.0..=1.0).contains(&opacity)) {
        return Err(format!("图层 {layer_id} 的透明度必须在 0.0 到 1.0 之间。"));
    }
    Ok(())
}

fn interpolate(from: f32, to: f32, amount: f32, mode: Interpolation) -> f32 {
    let amount = amount.clamp(0.0, 1.0);
    let amount = match mode {
        Interpolation::Step => 0.0,
        Interpolation::Linear => amount,
        Interpolation::EaseInOut => amount * amount * (3.0 - 2.0 * amount),
    };
    from + (to - from) * amount
}

fn sample_float(
    keyframes: &[Keyframe],
    time_ms: u64,
    base: f32,
    value: impl Fn(&KeyframeValues) -> Option<f32>,
) -> f32 {
    let mut previous: Option<(&Keyframe, f32)> = None;

    for keyframe in keyframes {
        let Some(current_value) = value(&keyframe.values) else {
            continue;
        };

        if keyframe.time_ms <= time_ms {
            previous = Some((keyframe, current_value));
            continue;
        }

        if let Some((previous_keyframe, previous_value)) = previous {
            let span = keyframe.time_ms - previous_keyframe.time_ms;
            let elapsed = time_ms - previous_keyframe.time_ms;
            let amount = if span == 0 {
                1.0
            } else {
                elapsed as f32 / span as f32
            };
            return interpolate(
                previous_value,
                current_value,
                amount,
                previous_keyframe.interpolation,
            );
        }

        // Before the first keyframe, preserve the unanimated base property.
        return base;
    }

    previous.map_or(base, |(_, value)| value)
}

/// Evaluate one layer at a timeline position without mutating the source track.
pub fn evaluate_track(
    track: &LayerTrack,
    time_ms: u64,
    base: LayerState,
) -> LayerState {
    let mut result = base;
    result.x = sample_float(&track.keyframes, time_ms, base.x, |v| v.x);
    result.y = sample_float(&track.keyframes, time_ms, base.y, |v| v.y);
    result.scale = sample_float(&track.keyframes, time_ms, base.scale, |v| v.scale);
    result.opacity = sample_float(&track.keyframes, time_ms, base.opacity, |v| v.opacity);
    result.rotation_deg =
        sample_float(&track.keyframes, time_ms, base.rotation_deg, |v| v.rotation_deg);

    let visibility = track
        .keyframes
        .iter()
        .filter_map(|keyframe| {
            keyframe
                .values
                .visible
                .map(|visible| (keyframe.time_ms, visible))
        })
        .take_while(|(keyframe_time, _)| *keyframe_time <= time_ms)
        .last()
        .or_else(|| {
            track
                .keyframes
                .iter()
                .find_map(|keyframe| keyframe.values.visible.map(|visible| (keyframe.time_ms, visible)))
        });
    result.visible = visibility.map_or(base.visible, |(_, visible)| visible);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keyframe(time_ms: u64, x: Option<f32>, interpolation: Interpolation) -> Keyframe {
        Keyframe {
            time_ms,
            interpolation,
            values: KeyframeValues {
                x,
                ..Default::default()
            },
        }
    }

    #[test]
    fn linear_interpolation_produces_midpoint() {
        let track = LayerTrack {
            layer_id: "character".to_string(),
            keyframes: vec![
                keyframe(0, Some(0.0), Interpolation::Linear),
                keyframe(1_000, Some(100.0), Interpolation::Linear),
            ],
        };
        let state = evaluate_track(&track, 500, LayerState::default());
        assert_eq!(state.x, 50.0);
    }

    #[test]
    fn step_interpolation_holds_previous_value() {
        let track = LayerTrack {
            layer_id: "character".to_string(),
            keyframes: vec![
                keyframe(0, Some(10.0), Interpolation::Step),
                keyframe(1_000, Some(90.0), Interpolation::Linear),
            ],
        };
        assert_eq!(evaluate_track(&track, 500, LayerState::default()).x, 10.0);
        assert_eq!(evaluate_track(&track, 1_000, LayerState::default()).x, 90.0);
    }

    #[test]
    fn ease_in_out_has_smooth_midpoint() {
        let track = LayerTrack {
            layer_id: "character".to_string(),
            keyframes: vec![
                keyframe(0, Some(0.0), Interpolation::EaseInOut),
                keyframe(1_000, Some(100.0), Interpolation::Linear),
            ],
        };
        assert_eq!(evaluate_track(&track, 250, LayerState::default()).x, 15.625);
    }

    #[test]
    fn properties_without_keyframes_keep_the_base_value() {
        let track = LayerTrack {
            layer_id: "character".to_string(),
            keyframes: vec![keyframe(0, Some(20.0), Interpolation::Linear)],
        };
        let base = LayerState { y: 45.0, scale: 1.5, ..Default::default() };
        let state = evaluate_track(&track, 500, base);
        assert_eq!(state.x, 20.0);
        assert_eq!(state.y, 45.0);
        assert_eq!(state.scale, 1.5);
    }

    #[test]
    fn visibility_is_step_based_and_keeps_base_before_first_keyframe() {
        let track = LayerTrack {
            layer_id: "character".to_string(),
            keyframes: vec![
                Keyframe {
                    time_ms: 100,
                    interpolation: Interpolation::Linear,
                    values: KeyframeValues { visible: Some(false), ..Default::default() },
                },
                Keyframe {
                    time_ms: 500,
                    interpolation: Interpolation::Linear,
                    values: KeyframeValues { visible: Some(true), ..Default::default() },
                },
            ],
        };
        assert!(evaluate_track(&track, 50, LayerState::default()).visible);
        assert!(!evaluate_track(&track, 300, LayerState::default()).visible);
        assert!(evaluate_track(&track, 500, LayerState::default()).visible);
    }

    #[test]
    fn loop_and_ping_pong_map_elapsed_time() {
        let mut document = AnimationDocument { duration_ms: 1_000, ..Default::default() };
        assert_eq!(document.timeline_time(1_250), 250);
        document.loop_mode = LoopMode::Once;
        assert_eq!(document.timeline_time(1_250), 1_000);
        document.loop_mode = LoopMode::PingPong;
        assert_eq!(document.timeline_time(1_250), 750);
        assert_eq!(document.timeline_time(2_000), 0);
    }

    #[test]
    fn animation_document_round_trips_json() {
        let document = AnimationDocument {
            tracks: vec![LayerTrack {
                layer_id: "character".to_string(),
                keyframes: vec![keyframe(0, Some(12.5), Interpolation::EaseInOut)],
            }],
            ..Default::default()
        };
        let json = document.to_json().expect("serialize");
        let decoded = AnimationDocument::from_json(&json).expect("deserialize");
        assert_eq!(decoded, document);
    }

    #[test]
    fn validation_rejects_duplicate_layer_ids_and_unsorted_keyframes() {
        let duplicate = AnimationDocument {
            tracks: vec![
                LayerTrack { layer_id: "same".into(), keyframes: vec![] },
                LayerTrack { layer_id: "same".into(), keyframes: vec![] },
            ],
            ..Default::default()
        };
        assert!(duplicate.validate().is_err());

        let unsorted = AnimationDocument {
            tracks: vec![LayerTrack {
                layer_id: "character".into(),
                keyframes: vec![
                    keyframe(500, Some(1.0), Interpolation::Linear),
                    keyframe(100, Some(2.0), Interpolation::Linear),
                ],
            }],
            ..Default::default()
        };
        assert!(unsorted.validate().is_err());
    }

    #[test]
    fn validation_rejects_non_finite_and_out_of_range_values() {
        let invalid = AnimationDocument {
            tracks: vec![LayerTrack {
                layer_id: "character".into(),
                keyframes: vec![keyframe(0, Some(f32::NAN), Interpolation::Linear)],
            }],
            ..Default::default()
        };
        assert!(invalid.validate().is_err());
    }

    #[test]
    fn document_evaluates_layer_using_looped_timeline() {
        let document = AnimationDocument {
            duration_ms: 1_000,
            tracks: vec![LayerTrack {
                layer_id: "character".to_string(),
                keyframes: vec![
                    keyframe(0, Some(0.0), Interpolation::Linear),
                    keyframe(1_000, Some(100.0), Interpolation::Linear),
                ],
            }],
            ..Default::default()
        };
        let state = document.evaluate_layer("character", 1_500, LayerState::default());
        assert_eq!(state.x, 50.0);
    }

    #[test]
    fn properties_keep_base_values_before_their_first_keyframe() {
        let track = LayerTrack {
            layer_id: "character".to_string(),
            keyframes: vec![keyframe(100, Some(80.0), Interpolation::Linear)],
        };
        let base = LayerState { x: 12.0, ..Default::default() };
        assert_eq!(evaluate_track(&track, 50, base).x, 12.0);
        assert_eq!(evaluate_track(&track, 100, base).x, 80.0);
    }

    #[test]
    fn zero_duration_timeline_is_safe_even_before_validation() {
        let document = AnimationDocument { duration_ms: 0, ..Default::default() };
        assert_eq!(document.timeline_time(500), 0);
    }

}
