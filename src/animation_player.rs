//! Runtime timeline clock and layer-state evaluation shared by the desktop player.
//!
//! The manifest key passed to `state_for_manifest_key` must be the original first
//! field from config/layers.txt. This intentionally matches the editor's stable-ID
//! algorithm, which hashes the manifest text rather than a resolved absolute path.

use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

use crate::animation::{AnimationDocument, LayerState};

pub struct AnimationPlayer {
    document: AnimationDocument,
    started_at: Instant,
    paused_at: Option<Instant>,
    paused_total: Duration,
}

impl AnimationPlayer {
    /// Load config/animation.json. A missing or invalid file safely falls back
    /// to the default empty timeline, keeping static wallpaper startup available.
    pub fn load(project_root: &Path) -> Self {
        let path = project_root.join("config").join("animation.json");
        let document = match fs::read_to_string(&path) {
            Ok(json) => match AnimationDocument::from_json(&json) {
                Ok(document) => document,
                Err(error) => {
                    eprintln!("动画配置无效，使用默认时间轴：{error}");
                    AnimationDocument::default()
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                AnimationDocument::default()
            }
            Err(error) => {
                eprintln!("无法读取动画配置，使用默认时间轴：{error}");
                AnimationDocument::default()
            }
        };

        Self {
            document,
            started_at: Instant::now(),
            paused_at: None,
            paused_total: Duration::ZERO,
        }
    }

    pub fn document(&self) -> &AnimationDocument {
        &self.document
    }

    /// Reload the saved animation document and restart its clock at time zero.
    /// This is intended for the desktop renderer's configuration-refresh path.
    pub fn reload(&mut self, project_root: &Path) {
        let path = project_root.join("config").join("animation.json");
        let document = match fs::read_to_string(&path) {
            Ok(json) => match AnimationDocument::from_json(&json) {
                Ok(document) => document,
                Err(error) => {
                    eprintln!("动画配置无效，保留当前动画：{error}");
                    return;
                }
            },
            Err(error) => {
                eprintln!("无法重新读取动画配置，保留当前动画：{error}");
                return;
            }
        };

        // Reloading configuration must not unexpectedly resume a player that
        // the user explicitly paused from the tray.
        let was_paused = self.is_paused();
        self.document = document;
        self.started_at = Instant::now();
        self.paused_at = was_paused.then(Instant::now);
        self.paused_total = Duration::ZERO;
    }

    /// Evaluate a layer at an explicit elapsed time using the document's loop mode.
    pub fn state_at_elapsed(
        &self,
        manifest_key: &str,
        elapsed_ms: u64,
        base: LayerState,
    ) -> LayerState {
        self.state_for_manifest_key(manifest_key, elapsed_ms, base)
    }

    /// The validated document constrains this to 1..=120 FPS.
    pub fn fps(&self) -> u32 {
        self.document.fps.clamp(1, 120)
    }

    /// Minimum spacing between rendered animation frames.
    pub fn frame_interval(&self) -> Duration {
        Duration::from_nanos(1_000_000_000_u64 / u64::from(self.fps()))
    }

    /// Once-mode playback is complete after reaching the document duration.
    pub fn is_finished(&self) -> bool {
        matches!(self.document.loop_mode, crate::animation::LoopMode::Once)
            && self.elapsed_ms() >= self.document.duration_ms
    }

    /// Current timeline position after applying Loop / Once / PingPong rules.
    pub fn timeline_time_ms(&self) -> u64 {
        self.document.timeline_time(self.elapsed_ms())
    }

    /// Pause the animation clock without changing its current timeline position.
    pub fn pause(&mut self) {
        if self.paused_at.is_none() {
            self.paused_at = Some(Instant::now());
        }
    }

    /// Resume the animation clock without a time jump.
    pub fn resume(&mut self) {
        if let Some(paused_at) = self.paused_at.take() {
            self.paused_total += paused_at.elapsed();
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused_at.is_some()
    }

    pub fn elapsed_ms(&self) -> u64 {
        let elapsed = self
            .paused_at
            .unwrap_or_else(Instant::now)
            .duration_since(self.started_at)
            .saturating_sub(self.paused_total);
        elapsed.as_millis().min(u128::from(u64::MAX)) as u64
    }

    /// Evaluate one layer using the same stable ID as the timeline editor.
    pub fn state_for_manifest_key(
        &self,
        manifest_key: &str,
        elapsed_ms: u64,
        base: LayerState,
    ) -> LayerState {
        let layer_id = stable_layer_id(manifest_key);
        self.document.evaluate_layer(&layer_id, elapsed_ms, base)
    }

    pub fn current_state(&self, manifest_key: &str, base: LayerState) -> LayerState {
        self.state_for_manifest_key(manifest_key, self.elapsed_ms(), base)
    }

    /// Evaluate all scene layers against one shared clock snapshot.
    ///
    /// Keeping the elapsed time identical for every layer prevents visible
    /// drift when a renderer evaluates a scene containing many animated layers.
    pub fn states_for_layers(
        &self,
        layers: &[crate::scene::ImageLayer],
    ) -> Vec<LayerState> {
        let elapsed_ms = self.elapsed_ms();
        layers
            .iter()
            .map(|layer| {
                let base = LayerState {
                    x: layer.x as f32,
                    y: layer.y as f32,
                    scale: layer.scale,
                    opacity: f32::from(layer.opacity) / 255.0,
                    rotation_deg: 0.0,
                    visible: layer.visible,
                };
                self.state_for_manifest_key(&layer.manifest_key, elapsed_ms, base)
            })
            .collect()
    }
}

pub(crate) fn stable_layer_id(manifest_key: &str) -> String {
    let normalized = manifest_key.replace('\\', "/").to_lowercase();
    format!("layer_{:016x}", stable_hash(normalized.as_bytes()))
}

fn stable_hash(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325_u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::{Interpolation, Keyframe, KeyframeValues, LayerTrack};

    #[test]
    fn stable_id_matches_editor_path_normalization() {
        assert_eq!(
            stable_layer_id("ASSETS\\CHARACTER.PNG"),
            stable_layer_id("assets/character.png")
        );
        let player = AnimationPlayer {
            document: AnimationDocument::default(),
            started_at: Instant::now(),
            paused_at: None,
            paused_total: Duration::ZERO,
        };
        let state = player.state_for_manifest_key(
            "ASSETS\\CHARACTER.PNG",
            0,
            LayerState::default(),
        );
        assert_eq!(state, LayerState::default());
    }

    #[test]
    fn manifest_key_resolves_the_editor_track_id() {
        let key = "assets/character.png";
        let id = stable_layer_id(key);
        let document = AnimationDocument {
            tracks: vec![LayerTrack {
                layer_id: id,
                keyframes: vec![
                    Keyframe {
                        time_ms: 0,
                        interpolation: Interpolation::Linear,
                        values: KeyframeValues { x: Some(10.0), ..Default::default() },
                    },
                    Keyframe {
                        time_ms: 1_000,
                        interpolation: Interpolation::Linear,
                        values: KeyframeValues { x: Some(110.0), ..Default::default() },
                    },
                ],
            }],
            ..Default::default()
        };
        let player = AnimationPlayer {
            document,
            started_at: Instant::now(),
            paused_at: None,
            paused_total: Duration::ZERO,
        };
        let state = player.state_for_manifest_key(key, 500, LayerState::default());
        assert_eq!(state.x, 60.0);
    }

    #[test]
    fn scene_layers_are_evaluated_from_one_clock_snapshot_with_manifest_defaults() {
        let key = "assets/character.png";
        let id = stable_layer_id(key);
        let document = AnimationDocument {
            duration_ms: 1_000,
            tracks: vec![LayerTrack {
                layer_id: id,
                keyframes: vec![Keyframe {
                    time_ms: 0,
                    interpolation: Interpolation::Linear,
                    values: KeyframeValues {
                        x: Some(125.0),
                        opacity: Some(0.5),
                        ..Default::default()
                    },
                }],
            }],
            ..Default::default()
        };
        let player = AnimationPlayer {
            document,
            started_at: Instant::now(),
            paused_at: Some(Instant::now()),
            paused_total: Duration::ZERO,
        };
        let layers = vec![
            crate::scene::ImageLayer::new("C:/character.png")
                .with_manifest_key(key)
                .with_position(10, 20)
                .with_opacity(200)
                .with_visibility(false)
                .with_scale(1.5),
            crate::scene::ImageLayer::new("C:/background.png")
                .with_manifest_key("assets/background.png")
                .with_position(30, 40),
        ];

        let states = player.states_for_layers(&layers);
        assert_eq!(states.len(), 2);
        assert_eq!(states[0].x, 125.0);
        assert_eq!(states[0].y, 20.0);
        assert_eq!(states[0].scale, 1.5);
        assert_eq!(states[0].opacity, 0.5);
        assert!(!states[0].visible);
        assert_eq!(states[1].x, 30.0);
        assert_eq!(states[1].y, 40.0);
        assert_eq!(states[1].opacity, 1.0);
        assert!(states[1].visible);
    }

    #[test]
    fn frame_rate_is_clamped_and_exposes_a_stable_interval() {
        let mut document = AnimationDocument::default();
        document.fps = 60;
        let player = AnimationPlayer {
            document,
            started_at: Instant::now(),
            paused_at: None,
            paused_total: Duration::ZERO,
        };
        assert_eq!(player.fps(), 60);
        assert_eq!(player.frame_interval(), Duration::from_nanos(16_666_666));
    }

    #[test]
    fn once_mode_reports_completion_at_duration() {
        let mut document = AnimationDocument::default();
        document.loop_mode = crate::animation::LoopMode::Once;
        document.duration_ms = 10;
        let player = AnimationPlayer {
            document,
            started_at: Instant::now() - Duration::from_millis(20),
            paused_at: None,
            paused_total: Duration::ZERO,
        };
        assert!(player.is_finished());
        assert_eq!(player.timeline_time_ms(), 10);
    }

    #[test]
    fn failed_reload_keeps_the_previous_document_and_clock() {
        let mut player = AnimationPlayer {
            document: AnimationDocument { duration_ms: 321, ..Default::default() },
            started_at: Instant::now() - Duration::from_millis(25),
            paused_at: None,
            paused_total: Duration::ZERO,
        };
        let before = player.elapsed_ms();
        let root = std::env::temp_dir().join(format!(
            "rustwallpaper-missing-config-{}",
            std::process::id()
        ));
        player.reload(&root);
        assert_eq!(player.document().duration_ms, 321);
        assert!(player.elapsed_ms() >= before);
    }

    #[test]
    fn successful_reload_preserves_paused_state_and_restarts_at_zero() {
        let root = std::env::temp_dir().join(format!(
            "rustwallpaper-reload-paused-{}",
            std::process::id()
        ));
        let config = root.join("config");
        fs::create_dir_all(&config).expect("create config directory");
        let document = AnimationDocument {
            duration_ms: 2_000,
            ..Default::default()
        };
        fs::write(
            config.join("animation.json"),
            document.to_json().expect("serialize animation"),
        )
        .expect("write animation");

        let mut player = AnimationPlayer {
            document: AnimationDocument::default(),
            started_at: Instant::now() - Duration::from_millis(500),
            paused_at: None,
            paused_total: Duration::ZERO,
        };
        player.pause();
        player.reload(&root);

        assert!(player.is_paused());
        assert_eq!(player.document().duration_ms, 2_000);
        assert_eq!(player.elapsed_ms(), 0);
        player.resume();
        assert!(!player.is_paused());

        fs::remove_dir_all(root).expect("remove temporary config");
    }

    #[test]
    fn pause_and_resume_keep_the_clock_running_without_paused_time() {
        let mut player = AnimationPlayer {
            document: AnimationDocument::default(),
            started_at: Instant::now() - Duration::from_millis(40),
            paused_at: None,
            paused_total: Duration::ZERO,
        };
        player.pause();
        let paused_time = player.elapsed_ms();
        std::thread::sleep(Duration::from_millis(20));
        assert!(player.elapsed_ms() <= paused_time + 2);
        player.resume();
        assert!(!player.is_paused());
        assert!(player.elapsed_ms() >= paused_time);
    }
}
