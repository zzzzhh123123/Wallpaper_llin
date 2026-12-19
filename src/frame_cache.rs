//! Deterministic, disk-backed cache of fully composited animation frames.
use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    collections::HashSet,
    sync::{mpsc::{self, Receiver, Sender, SyncSender, TrySendError}, Arc, Mutex},
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

use image::{codecs::jpeg::JpegEncoder, DynamicImage};
use serde::{Deserialize, Serialize};

use crate::{
    animation::{AnimationDocument, LayerState},
    scene::{AnimatedScene, ImageLayer},
};

const CACHE_VERSION: u32 = 1;
const JPEG_QUALITY: u8 = 80;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrameCacheManifest {
    pub version: u32,
    pub cache_key: String,
    pub config_hash: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub duration_ms: u64,
    pub frame_count: u64,
    pub jpeg_quality: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ActiveFrameCache {
    cache_key: String,
    config_hash: String,
}

pub struct FrameCacheWorker {
    request_tx: SyncSender<u64>,
    result_rx: Receiver<(u64, Result<image::RgbaImage, String>)>,
    pending: Arc<Mutex<HashSet<u64>>>,
}

impl FrameCacheWorker {
    /// Start a decoder thread with bounded request/result queues.
    pub fn new(cache: FrameCache) -> Self {
        let (request_tx, request_rx) = mpsc::sync_channel::<u64>(3);
        let (result_tx, result_rx) = mpsc::sync_channel::<(u64, Result<image::RgbaImage, String>)>(3);
        let pending = Arc::new(Mutex::new(HashSet::new()));
        thread::spawn(move || {
            while let Ok(index) = request_rx.recv() {
                let decoded = decode_frame(&cache, index);
                if result_tx.send((index, decoded)).is_err() {
                    break;
                }
            }
        });
        Self { request_tx, result_rx, pending }
    }

    /// Queue a frame without blocking the render thread.
    pub fn request(&self, index: u64) {
        let Ok(mut pending) = self.pending.lock() else { return; };
        if !pending.insert(index) { return; }
        match self.request_tx.try_send(index) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {
                pending.remove(&index);
            }
        }
    }

    /// Return one decoded frame if the worker has finished it.
    pub fn try_receive(&self) -> Option<(u64, Result<image::RgbaImage, String>)> {
        let result = self.result_rx.try_recv().ok()?;
        if let Ok(mut pending) = self.pending.lock() {
            pending.remove(&result.0);
        }
        Some(result)
    }

    /// Keep up to three frames in flight, starting at the requested index.
    pub fn prefetch_three(&self, first: u64, frame_count: u64) {
        if frame_count == 0 { return; }
        for offset in 0..3_u64 {
            self.request((first + offset) % frame_count);
        }
    }
}

#[derive(Debug, Clone)]
pub struct FrameCache {
    pub directory: PathBuf,
    pub manifest: FrameCacheManifest,
}

impl FrameCache {
    pub fn frame_path(&self, index: u64) -> PathBuf {
        self.directory.join(format!("frame_{index:08}.jpg"))
    }
}

/// Build every frame into a temporary sibling directory. The final cache only
/// becomes visible after all frames and the manifest have been written.
pub fn build_frame_cache(
    project_root: &Path,
    scene: &AnimatedScene,
    layers: &[ImageLayer],
    document: &AnimationDocument,
    width: u32,
    height: u32,
) -> Result<FrameCache, String> {
    build_frame_cache_with_status(project_root, scene, layers, document, width, height, None)
}

pub fn build_frame_cache_with_status(
    project_root: &Path,
    scene: &AnimatedScene,
    layers: &[ImageLayer],
    document: &AnimationDocument,
    width: u32,
    height: u32,
    status: Option<&Sender<String>>,
) -> Result<FrameCache, String> {
    document.validate()?;
    if layers.is_empty() {
        return Err("没有图层，无法生成动画帧缓存。".into());
    }
    if width == 0 || height == 0 {
        return Err("缓存画布尺寸无效。".into());
    }

    let cache_key = make_cache_key(project_root, layers, document, width, height)?;
    let config_hash = config_hash(project_root)?;
    let root = project_root.join("cache").join("animation");
    fs::create_dir_all(&root).map_err(|e| format!("创建动画缓存目录失败：{e}"))?;
    let final_dir = root.join(&cache_key);
    let build_id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp_dir = root.join(format!(".tmp-{cache_key}-{}-{build_id}", std::process::id()));
    let backup_dir = root.join(format!(".old-{cache_key}-{}-{build_id}", std::process::id()));

    let frame_count = document
        .duration_ms
        .saturating_mul(u64::from(document.fps))
        .saturating_add(999)
        / 1_000;
    let frame_count = frame_count.max(1);

    let manifest = FrameCacheManifest {
        version: CACHE_VERSION,
        cache_key: cache_key.clone(),
        config_hash: config_hash.clone(),
        width,
        height,
        fps: document.fps,
        duration_ms: document.duration_ms,
        frame_count,
        jpeg_quality: JPEG_QUALITY,
    };

    if cache_is_complete(&final_dir, &manifest) {
        publish_active_cache(&root, &cache_key, &config_hash)?;
        return Ok(FrameCache { directory: final_dir, manifest });
    }

    fs::create_dir(&temp_dir).map_err(|e| format!("创建临时缓存目录失败：{e}"))?;

    let result = (|| -> Result<(), String> {
        for index in 0..frame_count {
            if index == 0 || index % 10 == 0 || index + 1 == frame_count {
                if let Some(status) = status {
                    let _ = status.send(format!("CACHE_PROGRESS:{}:{}", index + 1, frame_count));
                }
            }
            let elapsed_ms = index.saturating_mul(1_000) / u64::from(document.fps);
            let states = states_at(document, layers, elapsed_ms);
            let frame = scene
                .compose_frame(&states)
                .map_err(|e| format!("合成第 {index} 帧失败：{e}"))?;
            let path = temp_dir.join(format!("frame_{index:08}.jpg"));
            let file = File::create(&path)
                .map_err(|e| format!("创建第 {index} 帧缓存失败：{e}"))?;
            let mut writer = BufWriter::new(file);
            JpegEncoder::new_with_quality(&mut writer, JPEG_QUALITY)
                .encode_image(&DynamicImage::ImageRgba8(frame))
                .map_err(|e| format!("编码第 {index} 帧缓存失败：{e}"))?;
            writer.flush().map_err(|e| format!("写入第 {index} 帧缓存失败：{e}"))?;
        }

        let manifest_path = temp_dir.join("manifest.json");
        let manifest_json = serde_json::to_vec_pretty(&manifest)
            .map_err(|e| format!("序列化缓存清单失败：{e}"))?;
        fs::write(&manifest_path, manifest_json)
            .map_err(|e| format!("写入缓存清单失败：{e}"))?;

        // On Windows, deleting a non-empty cache directory while another
        // reader still has a file open can fail with ERROR_DIR_NOT_EMPTY (145).
        // Move the previous directory aside first, publish the complete new
        // directory, then clean up the backup on a best-effort basis.
        let had_previous = final_dir.exists();
        if had_previous {
            fs::rename(&final_dir, &backup_dir)
                .map_err(|e| format!("暂存旧动画缓存失败（可能仍被占用）：{e}"))?;
        }
        if let Err(error) = fs::rename(&temp_dir, &final_dir) {
            if had_previous {
                let _ = fs::rename(&backup_dir, &final_dir);
            }
            return Err(format!("发布动画缓存失败：{error}"));
        }
        if had_previous {
            if let Err(error) = fs::remove_dir_all(&backup_dir) {
                eprintln!("旧缓存暂时无法清理，已保留备份目录 {}：{error}", backup_dir.display());
            }
        }
        Ok(())
    })();

    if let Err(error) = result {
        let _ = fs::remove_dir_all(&temp_dir);
        return Err(error);
    }

    publish_active_cache(&root, &cache_key, &config_hash)?;
    Ok(FrameCache { directory: final_dir, manifest })
}

/// Read and validate the manifest before a player trusts a cache directory.
pub fn load_frame_cache(directory: &Path, expected_key: &str) -> Result<FrameCache, String> {
    let path = directory.join("manifest.json");
    let bytes = fs::read(&path).map_err(|e| format!("读取缓存清单失败：{e}"))?;
    let manifest: FrameCacheManifest =
        serde_json::from_slice(&bytes).map_err(|e| format!("缓存清单损坏：{e}"))?;
    if manifest.version != CACHE_VERSION || manifest.cache_key != expected_key {
        return Err("动画帧缓存版本或校验标识不匹配。".into());
    }
    Ok(FrameCache { directory: directory.to_path_buf(), manifest })
}


fn publish_active_cache(root: &Path, cache_key: &str, config_hash: &str) -> Result<(), String> {
    let active = ActiveFrameCache {
        cache_key: cache_key.to_string(),
        config_hash: config_hash.to_string(),
    };
    let active_path = root.join("current.json");
    let active_temp = root.join(format!(
        ".current-{}-{}.json.tmp",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos()
    ));
    let active_bytes = serde_json::to_vec_pretty(&active)
        .map_err(|e| format!("序列化活动缓存指针失败：{e}"))?;
    fs::write(&active_temp, active_bytes)
        .map_err(|e| format!("写入活动缓存指针失败：{e}"))?;
    if active_path.exists() {
        fs::remove_file(&active_path)
            .map_err(|e| format!("替换活动缓存指针失败：{e}"))?;
    }
    fs::rename(&active_temp, &active_path)
        .map_err(|e| format!("发布活动缓存指针失败：{e}"))?;
    Ok(())
}

/// Load the last fully published cache if it still matches the saved project.
/// This intentionally does not inspect source image files, so cached playback
/// survives when an original image is moved or deleted.
pub fn load_active_frame_cache(
    project_root: &Path,
    width: u32,
    height: u32,
    document: &AnimationDocument,
) -> Result<FrameCache, String> {
    let root = project_root.join("cache").join("animation");
    let bytes = fs::read(root.join("current.json"))
        .map_err(|e| format!("读取活动动画缓存指针失败：{e}"))?;
    let active: ActiveFrameCache = serde_json::from_slice(&bytes)
        .map_err(|e| format!("活动动画缓存指针损坏：{e}"))?;
    let actual_config_hash = config_hash(project_root)?;
    if active.config_hash != actual_config_hash {
        return Err("动画或图层配置已变化，活动缓存已过期。".into());
    }
    let directory = root.join(&active.cache_key);
    let cache = load_frame_cache(&directory, &active.cache_key)?;
    if cache.manifest.config_hash != active.config_hash
        || cache.manifest.width != width
        || cache.manifest.height != height
        || cache.manifest.fps != document.fps
        || cache.manifest.duration_ms != document.duration_ms
    {
        return Err("活动动画缓存与当前项目参数不匹配。".into());
    }
    Ok(cache)
}

fn config_hash(project_root: &Path) -> Result<String, String> {
    let mut bytes = fs::read(project_root.join("config").join("layers.txt"))
        .map_err(|e| format!("读取图层配置用于缓存校验失败：{e}"))?;
    bytes.push(0);
    bytes.extend_from_slice(&fs::read(project_root.join("config").join("animation.json"))
        .map_err(|e| format!("读取动画配置用于缓存校验失败：{e}"))?);
    Ok(format!("{:016x}", stable_hash(&bytes)))
}

/// Decode a cached JPEG frame. A missing/corrupt frame is reported to the
/// caller, which can fall back to real-time scene composition.
pub fn decode_frame(cache: &FrameCache, index: u64) -> Result<image::RgbaImage, String> {
    if index >= cache.manifest.frame_count {
        return Err("请求的动画缓存帧超出范围。".into());
    }
    let path = cache.frame_path(index);
    let image = image::open(&path)
        .map_err(|e| format!("缓存帧缺失或无法解码（{}）：{e}", path.display()))?;
    let rgba = image.to_rgba8();
    if rgba.width() != cache.manifest.width || rgba.height() != cache.manifest.height {
        return Err(format!("缓存帧尺寸不匹配：{}", path.display()));
    }
    Ok(rgba)
}

fn cache_is_complete(directory: &Path, expected: &FrameCacheManifest) -> bool {
    let Ok(bytes) = fs::read(directory.join("manifest.json")) else { return false };
    let Ok(actual) = serde_json::from_slice::<FrameCacheManifest>(&bytes) else { return false };
    actual.version == expected.version
        && actual.cache_key == expected.cache_key
        && actual.config_hash == expected.config_hash
        && actual.frame_count == expected.frame_count
        && actual.width == expected.width
        && actual.height == expected.height
        && (0..actual.frame_count).all(|index| {
            let path = directory.join(format!("frame_{index:08}.jpg"));
            path.is_file() && fs::metadata(path).is_ok_and(|m| m.len() > 0)
        })
}

fn states_at(
    document: &AnimationDocument,
    layers: &[ImageLayer],
    elapsed_ms: u64,
) -> Vec<LayerState> {
    layers.iter().map(|layer| {
        let base = LayerState {
            x: layer.x as f32,
            y: layer.y as f32,
            scale: layer.scale,
            opacity: f32::from(layer.opacity) / 255.0,
            rotation_deg: 0.0,
            visible: layer.visible,
        };
        let id = crate::animation_player::stable_layer_id(&layer.manifest_key);
        document.evaluate_layer(&id, elapsed_ms, base)
    }).collect()
}

fn make_cache_key(
    project_root: &Path,
    layers: &[ImageLayer],
    document: &AnimationDocument,
    width: u32,
    height: u32,
) -> Result<String, String> {
    let mut bytes = serde_json::to_vec(document)
        .map_err(|e| format!("计算动画缓存标识失败：{e}"))?;
    bytes.extend_from_slice(&width.to_le_bytes());
    bytes.extend_from_slice(&height.to_le_bytes());
    bytes.extend_from_slice(&CACHE_VERSION.to_le_bytes());
    for layer in layers {
        bytes.extend_from_slice(layer.manifest_key.as_bytes());
        bytes.push(0);
        bytes.extend_from_slice(&layer.x.to_le_bytes());
        bytes.extend_from_slice(&layer.y.to_le_bytes());
        bytes.push(layer.opacity);
        bytes.push(u8::from(layer.visible));
        bytes.extend_from_slice(&layer.scale.to_bits().to_le_bytes());

        let metadata = fs::metadata(&layer.source)
            .map_err(|e| format!("图层素材不可用，无法生成播放缓存（{}）：{e}", layer.source.display()))?;
        bytes.extend_from_slice(&metadata.len().to_le_bytes());
        if let Ok(modified) = metadata.modified() {
            let nanos = modified.duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
            bytes.extend_from_slice(&nanos.to_le_bytes());
        }
        // Include the resolved source path so replacing a layer with a different
        // file of the same size and timestamp does not silently reuse old frames.
        bytes.extend_from_slice(layer.source.to_string_lossy().as_bytes());
        bytes.push(0);
    }
    Ok(format!("{:016x}", stable_hash(&bytes)))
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

    #[test]
    fn cache_frame_names_are_zero_padded_and_stable() {
        let cache = FrameCache {
            directory: PathBuf::from("cache"),
            manifest: FrameCacheManifest {
                version: CACHE_VERSION, cache_key: "abc".into(), config_hash: "cfg".into(),
                width: 10, height: 10, fps: 30, duration_ms: 1_000,
                frame_count: 30, jpeg_quality: JPEG_QUALITY,
            },
        };
        assert!(cache.frame_path(7).ends_with("frame_00000007.jpg"));
    }

    #[test]
    fn frame_count_rounds_up_to_cover_the_timeline() {
        let duration_ms = 1_001_u64;
        let fps = 30_u64;
        let count = duration_ms * fps + 999;
        assert_eq!(count / 1_000, 31);
    }
}
