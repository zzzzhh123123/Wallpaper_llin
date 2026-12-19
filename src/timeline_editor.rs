use crate::animation::{
    AnimationDocument, Interpolation, Keyframe, KeyframeValues, LayerState, LayerTrack, LoopMode,
};
use crate::image_decode::load_preview_rgba;
use crate::scene::ImageScene;
use eframe::egui;
use rfd::FileDialog;
#[cfg(windows)]
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{LPARAM, WPARAM},
        UI::WindowsAndMessaging::{FindWindowW, PostMessageW},
    },
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone)]
struct LayerInfo {
    id: String,
    name: String,
    path: PathBuf,
    base: LayerState,
    source_size: [u32; 2],
    texture: Option<egui::TextureHandle>,
    load_error: Option<String>,
}

pub struct TimelineEditor {
    root: PathBuf,
    layers: Vec<LayerInfo>,
    doc: AnimationDocument,
    proposal: Option<AnimationDocument>,
    pasted: String,
    layer: usize,
    frame: Option<usize>,
    playhead: u64,
    playing: bool,
    last_tick: Instant,
    drag_start: Option<(usize, egui::Pos2, LayerState, egui::Vec2)>,
    resize_start: Option<(usize, egui::Pos2, f32)>,
    status: String,
    cache_status_rx: Option<Receiver<String>>,
    apply_after_cache: bool,
}

fn configure_chinese_font(ctx: &egui::Context) -> bool {
    // Reuse fonts installed by Windows; do not bundle or download font files.
    let windows_dir = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let fonts_dir = windows_dir.join("Fonts");
    let candidates = [
        fonts_dir.join("simhei.ttf"),
        fonts_dir.join("msyh.ttf"),
        fonts_dir.join("Deng.ttf"),
        fonts_dir.join("simsun.ttf"),
    ];

    for path in candidates {
        let Ok(bytes) = fs::read(&path) else { continue };
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert(
            "windows_chinese".to_owned(),
            egui::FontData::from_owned(bytes).into(),
        );
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "windows_chinese".to_owned());
        fonts
            .families
            .entry(egui::FontFamily::Monospace)
            .or_default()
            .insert(0, "windows_chinese".to_owned());
        ctx.set_fonts(fonts);
        return true;
    }
    false
}

impl TimelineEditor {
    pub fn new(cc: &eframe::CreationContext<'_>, root: PathBuf) -> Self {
        let has_chinese_font = configure_chinese_font(&cc.egui_ctx);
        let mut layers = read_layers(&root, &root.join("config").join("layers.txt"));
        let mut loaded = 0usize;
        let mut image_errors = Vec::new();
        for layer in &mut layers {
            match load_preview_rgba(&layer.path, 1600, 900) {
                Ok((width, height, pixels)) => {
                    let image = egui::ColorImage::from_rgba_unmultiplied(
                        [width as usize, height as usize],
                        &pixels,
                    );
                    layer.texture = Some(cc.egui_ctx.load_texture(
                        layer.name.clone(),
                        image,
                        egui::TextureOptions::LINEAR,
                    ));
                    loaded += 1;
                }
                Err(error) => {
                    layer.load_error = Some(error.clone());
                    image_errors.push(format!("{}：{}", layer.name, error));
                }
            }
        }
        let path = root.join("config").join("animation.json");
        let doc = fs::read_to_string(path)
            .ok()
            .and_then(|s| AnimationDocument::from_json(&s).ok())
            .unwrap_or_default();
        let mut style = (*cc.egui_ctx.style()).clone();
        style.visuals = egui::Visuals::dark();
        cc.egui_ctx.set_style(style);
        let mut status = if has_chinese_font {
            format!(
                "中文字体已加载。已载入 {loaded}/{} 个图层预览。",
                layers.len()
            )
        } else {
            format!(
                "未找到 Windows 中文字体。已载入 {loaded}/{} 个图层预览。",
                layers.len()
            )
        };
        if !image_errors.is_empty() {
            status.push_str(&format!(" 图片读取问题：{}", image_errors.join("；")));
        } else if layers.is_empty() {
            status.push_str("请检查 config/layers.txt 是否配置了图层。");
        }
        Self {
            root,
            layers,
            doc,
            proposal: None,
            pasted: String::new(),
            layer: 0,
            frame: None,
            playhead: 0,
            playing: false,
            last_tick: Instant::now(),
            drag_start: None,
            resize_start: None,
            status,
            cache_status_rx: None,
            apply_after_cache: false,
        }
    }

    fn selected_id(&self) -> Option<String> {
        self.layers.get(self.layer).map(|l| l.id.clone())
    }

    fn track_index(&self) -> Option<usize> {
        let id = self.selected_id()?;
        self.doc.tracks.iter().position(|t| t.layer_id == id)
    }

    fn add_keyframe(&mut self) {
        let Some(layer) = self.layers.get(self.layer).cloned() else {
            self.status = "当前没有可编辑图层。".into();
            return;
        };
        let time = self.playhead.min(self.doc.duration_ms);
        let ti = match self.doc.tracks.iter().position(|t| t.layer_id == layer.id) {
            Some(i) => i,
            None => {
                self.doc.tracks.push(LayerTrack {
                    layer_id: layer.id.clone(),
                    keyframes: vec![],
                });
                self.doc.tracks.len() - 1
            }
        };
        let values = KeyframeValues {
            x: Some(layer.base.x),
            y: Some(layer.base.y),
            scale: Some(layer.base.scale),
            opacity: Some(layer.base.opacity),
            rotation_deg: Some(0.0),
            visible: Some(layer.base.visible),
        };
        let track = &mut self.doc.tracks[ti];
        if let Some(i) = track.keyframes.iter().position(|k| k.time_ms == time) {
            track.keyframes[i].values = values;
            self.frame = Some(i);
        } else {
            let k = Keyframe {
                time_ms: time,
                interpolation: Interpolation::EaseInOut,
                values,
            };
            let i = track.keyframes.partition_point(|k| k.time_ms < time);
            track.keyframes.insert(i, k);
            self.frame = Some(i);
        }
        self.status = format!("已在 {time} ms 添加或更新关键帧。");
    }

    fn delete_keyframe(&mut self) {
        if let (Some(t), Some(k)) = (self.track_index(), self.frame) {
            if k < self.doc.tracks[t].keyframes.len() {
                self.doc.tracks[t].keyframes.remove(k);
                self.frame = None;
                self.status = "已删除关键帧。".into();
            }
        }
    }

    fn save(&mut self, apply_to_desktop: bool) {
        match self.doc.to_json() {
            Ok(json) => {
                let path = self.root.join("config").join("animation.json");
                match self.save_layers() {
                    Ok(()) => match atomic_write(&path, json.as_bytes()) {
                        Ok(()) => {
                            self.apply_after_cache = apply_to_desktop;
                            self.start_cache_build();
                            self.status = if apply_to_desktop {
                                "动画与图层配置已保存。正在生成缓存，完成后会自动应用到桌面……".into()
                            } else {
                                "动画与图层配置已保存，正在后台生成播放缓存。点击“应用到桌面”可在缓存完成后刷新壁纸。".into()
                            };
                        }
                        Err(e) => self.status = format!("图层配置已保存，但动画配置保存失败：{e}"),
                    },
                    Err(e) => self.status = format!("保存图层配置失败：{e}"),
                }
            }
            Err(e) => self.status = format!("动画校验失败，未保存：{e}"),
        }
    }

    fn start_cache_build(&mut self) {
        let root = self.root.clone();
        let document = self.doc.clone();
        let (tx, rx) = mpsc::channel::<String>();
        self.cache_status_rx = Some(rx);
        self.status = "动画配置已保存，正在后台准备逐帧播放缓存……".into();
        thread::spawn(move || {
            let result = (|| -> Result<PathBuf, String> {
                let (screen_width, screen_height) = crate::system::desktop::primary_screen_size();
                let (width, height) = ImageScene::recommended_render_size(
                    screen_width.max(1) as u32,
                    screen_height.max(1) as u32,
                );
                let manifest_path = root.join("config").join("layers.txt");
                let scene = ImageScene::from_manifest(width, height, &manifest_path, &root)?;
                let animated_scene = scene.prepare_animated().map_err(|e| format!("准备图层素材失败：{e}"))?;
                let cache = crate::frame_cache::build_frame_cache_with_status(
                    &root, &animated_scene, &scene.layers, &document, width, height, Some(&tx),
                )?;
                Ok(cache.directory)
            })();
            let message = match result {
                Ok(path) => format!("CACHE_DONE:OK:{}", path.display()),
                Err(error) => format!("CACHE_DONE:ERR:{error}"),
            };
            let _ = tx.send(message);
        });
    }

    fn accept_text(&mut self, text: &str) {
        let clean = text
            .trim()
            .trim_start_matches("```json")
            .trim_start_matches("```")
            .trim_end_matches("```")
            .trim();
        match AnimationDocument::from_json(clean) {
            Ok(candidate) => {
                if let Some(bad) = candidate
                    .tracks
                    .iter()
                    .find(|t| !self.layers.iter().any(|l| l.id == t.layer_id))
                {
                    self.status = format!("未知图层 ID：{}。原动画未改变。", bad.layer_id);
                    self.proposal = None;
                } else {
                    self.proposal = Some(candidate);
                    self.status = "方案通过结构校验。请检查轨道和关键帧摘要，再接受或拒绝。".into();
                }
            }
            Err(e) => {
                self.proposal = None;
                self.status = format!("JSON 校验失败，原动画未改变：{e}");
            }
        }
    }

    fn import_file(&mut self) {
        if let Some(path) = FileDialog::new()
            .add_filter("动画 JSON", &["json"])
            .pick_file()
        {
            match fs::read_to_string(path) {
                Ok(s) => self.accept_text(&s),
                Err(e) => self.status = format!("读取失败：{e}"),
            }
        }
    }


    fn import_images(&mut self, ctx: &egui::Context) {
        let Some(paths) = FileDialog::new()
            .add_filter("图片文件", &["png", "jpg", "jpeg", "bmp"])
            .pick_files()
        else {
            return;
        };

        let import_dir = self.root.join("assets").join("imported");
        if let Err(error) = fs::create_dir_all(&import_dir) {
            self.status = format!("无法创建图片目录：{error}");
            return;
        }

        let mut added = 0usize;
        let mut errors = Vec::new();
        for source in paths {
            let Some(file_name) = source.file_name().and_then(|name| name.to_str()) else {
                errors.push(format!("无法识别文件名：{}", source.display()));
                continue;
            };
            let original_name = Path::new(file_name);
            let stem = original_name.file_stem().and_then(|v| v.to_str()).unwrap_or("image");
            let extension = original_name.extension().and_then(|v| v.to_str()).unwrap_or("png");
            let mut destination = import_dir.join(file_name);
            let mut suffix = 1usize;
            while destination.exists() {
                destination = import_dir.join(format!("{stem}_{suffix}.{extension}"));
                suffix += 1;
            }
            if let Err(error) = fs::copy(&source, &destination) {
                errors.push(format!("复制 {} 失败：{error}", source.display()));
                continue;
            }
            let (source_width, source_height) = match image::image_dimensions(&destination) {
                Ok(size) if size.0 > 0 && size.1 > 0 => size,
                Ok(_) => {
                    let _ = fs::remove_file(&destination);
                    errors.push(format!("图片尺寸无效：{}", source.display()));
                    continue;
                }
                Err(error) => {
                    let _ = fs::remove_file(&destination);
                    errors.push(format!("无法读取 {}：{error}", source.display()));
                    continue;
                }
            };
            let (preview_width, preview_height, pixels) =
                match load_preview_rgba(&destination, 1600, 900) {
                    Ok(preview) => preview,
                    Err(error) => {
                        let _ = fs::remove_file(&destination);
                        errors.push(format!("预览加载失败 {}：{error}", source.display()));
                        continue;
                    }
                };
            let texture_image = egui::ColorImage::from_rgba_unmultiplied(
                [preview_width as usize, preview_height as usize],
                &pixels,
            );
            let texture = ctx.load_texture(
                destination.file_name().and_then(|v| v.to_str()).unwrap_or("imported-layer"),
                texture_image,
                egui::TextureOptions::LINEAR,
            );
            let relative = destination
                .strip_prefix(&self.root)
                .unwrap_or(&destination)
                .to_string_lossy()
                .replace('\\', "/");
            let id_key = relative.to_lowercase();
            let id = format!("layer_{:016x}", stable_hash(id_key.as_bytes()));
            if self.layers.iter().any(|layer| layer.id == id) {
                errors.push(format!("图层已存在，跳过：{file_name}"));
                let _ = fs::remove_file(&destination);
                continue;
            }

            let fit = (1920.0 / source_width as f32)
                .min(1080.0 / source_height as f32)
                .min(1.0);
            let base = LayerState {
                x: (1920.0 - source_width as f32 * fit) * 0.5,
                y: (1080.0 - source_height as f32 * fit) * 0.5,
                scale: fit,
                opacity: 1.0,
                rotation_deg: 0.0,
                visible: true,
            };
            let name = destination
                .file_name()
                .and_then(|v| v.to_str())
                .unwrap_or("导入图片")
                .to_string();
            self.layers.push(LayerInfo {
                id,
                name,
                path: destination,
                base,
                source_size: [source_width, source_height],
                texture: Some(texture),
                load_error: None,
            });
            self.layer = self.layers.len() - 1;
            self.frame = None;
            added += 1;
        }
        self.proposal = None;
        self.status = if errors.is_empty() {
            format!("已导入 {added} 张图片。点击“保存动画”保存图层配置。")
        } else {
            format!("已导入 {added} 张图片；部分文件未导入：{}", errors.join("；"))
        };
    }

    fn delete_layer(&mut self, index: usize) {
        if index >= self.layers.len() {
            return;
        }
        let removed = self.layers.remove(index);
        self.doc.tracks.retain(|track| track.layer_id != removed.id);
        if let Some(proposal) = self.proposal.as_mut() {
            proposal.tracks.retain(|track| track.layer_id != removed.id);
        }
        if self.layers.is_empty() {
            self.layer = 0;
        } else if self.layer > index {
            self.layer -= 1;
        } else if self.layer == index {
            self.layer = index.min(self.layers.len() - 1);
        }
        self.frame = None;
        self.drag_start = None;
        self.resize_start = None;
        self.status = format!(
            "已从场景删除图层“{}”；原图片文件保留。点击“保存动画”保存更改。",
            removed.name
        );
    }

    fn copy_ai_task(&mut self, ctx: &egui::Context) {
        let layer_json = self.layers.iter().map(|l| {
            format!("{{\"id\":{},\"name\":{},\"base\":{{\"x\":{},\"y\":{},\"scale\":{},\"opacity\":{},\"visible\":{}}}}}",
                serde_json::to_string(&l.id).unwrap_or_default(),
                serde_json::to_string(&l.name).unwrap_or_default(),
                l.base.x, l.base.y, l.base.scale, l.base.opacity, l.base.visible)
        }).collect::<Vec<_>>().join(",\n");
        let task = format!(
            "请为 RustWallpaper 制作可编辑的 2D 动态壁纸关键帧 JSON。不要调用 API，不要写代码。\n画布 1920x1080；时长 {} ms；FPS {}；循环模式 {:?}。\n图层清单：\n[{}]\n当前动画：\n{}\n只使用清单中的图层 ID 和 x、y、scale、opacity、rotation_deg、visible 属性。scale 必须在 0.02..=8，opacity 在 0..=1，关键帧时间递增且不超过时长。动作克制自然，循环时首尾姿态一致。单张合并人物图只能整体移动、缩放、旋转、淡入淡出，不能独立眨眼或摆动头发。返回 version=1 的完整 JSON。",
            self.doc.duration_ms,
            self.doc.fps,
            self.doc.loop_mode,
            layer_json,
            self.doc.to_json().unwrap_or_else(|_| "{}".into())
        );
        ctx.copy_text(task);
        self.status = "任务已复制。请自行打开任意 AI，将内容粘贴给它；本软件不会连接 AI。".into();
    }

    fn write_state_at_playhead(&mut self, index: usize, state: LayerState) {
        let Some(layer) = self.layers.get(index) else {
            return;
        };
        let id = layer.id.clone();
        let time = self.playhead.min(self.doc.duration_ms);
        let ti = match self.doc.tracks.iter().position(|t| t.layer_id == id) {
            Some(i) => i,
            None => {
                self.doc.tracks.push(LayerTrack {
                    layer_id: id,
                    keyframes: vec![],
                });
                self.doc.tracks.len() - 1
            }
        };
        let values = KeyframeValues {
            x: Some(state.x),
            y: Some(state.y),
            scale: Some(state.scale),
            opacity: Some(state.opacity),
            rotation_deg: Some(state.rotation_deg),
            visible: Some(state.visible),
        };
        let track = &mut self.doc.tracks[ti];
        if let Some(key) = track.keyframes.iter_mut().find(|k| k.time_ms == time) {
            key.values = values;
        } else {
            let at = track.keyframes.partition_point(|k| k.time_ms < time);
            track.keyframes.insert(
                at,
                Keyframe {
                    time_ms: time,
                    interpolation: Interpolation::EaseInOut,
                    values,
                },
            );
        }
        self.frame = track.keyframes.iter().position(|k| k.time_ms == time);
    }

    fn move_layer(&mut self, index: usize, direction: isize) {
        let target = index as isize + direction;
        if index >= self.layers.len() || target < 0 || target >= self.layers.len() as isize {
            return;
        }
        self.layers.swap(index, target as usize);
        self.layer = target as usize;
        self.frame = None;
        self.status = "图层顺序已调整；保存动画时一并保存图层配置。".into();
    }

    fn save_layers(&self) -> Result<(), String> {
        let mut lines = Vec::new();
        lines.push("# path|x|y|opacity(0-255)|visible|scale".to_string());
        for layer in &self.layers {
            let path = layer
                .path
                .strip_prefix(&self.root)
                .unwrap_or(&layer.path)
                .to_string_lossy()
                .replace('\\', "/");
            if path.contains('|') {
                return Err(format!("图层路径包含不支持的字符 |：{path}"));
            }
            let opacity = (layer.base.opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
            lines.push(format!(
                "{}|{}|{}|{}|{}|{}",
                path, layer.base.x, layer.base.y, opacity, layer.base.visible, layer.base.scale
            ));
        }
        let path = self.root.join("config").join("layers.txt");
        atomic_write(&path, (lines.join("\n") + "\n").as_bytes())
    }

    fn draw_preview(&mut self, ui: &mut egui::Ui) {
        let width = ui.available_width().max(240.0).min(900.0);
        let height = width * 9.0 / 16.0;
        let (canvas, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
        let painter = ui.painter_at(canvas);
        painter.rect_filled(canvas, 3.0, egui::Color32::from_rgb(28, 31, 38));
        painter.rect_stroke(
            canvas,
            3.0,
            egui::Stroke::new(1.0, egui::Color32::from_gray(95)),
            egui::StrokeKind::Inside,
        );

        let sx = canvas.width() / 1920.0;
        let sy = canvas.height() / 1080.0;
        let time = self.playhead.min(self.doc.duration_ms);
        let preview_doc = self.proposal.as_ref().unwrap_or(&self.doc);
        let mut states = self
            .layers
            .iter()
            .map(|l| preview_doc.evaluate_layer(&l.id, time, l.base))
            .collect::<Vec<_>>();

        for index in (0..self.layers.len()).rev() {
            let layer = self.layers[index].clone();
            let mut state = states[index];
            let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
            let mut size = egui::vec2(
                layer.source_size[0] as f32 * sx,
                layer.source_size[1] as f32 * sy,
            ) * state.scale;
            let mut center = canvas.min
                + egui::vec2(
                    (state.x + layer.source_size[0] as f32 * 0.5) * sx,
                    (state.y + layer.source_size[1] as f32 * 0.5) * sy,
                );
            let mut rect = egui::Rect::from_center_size(center, size);
            let is_selected = self.layer == index && self.proposal.is_none();
            if self.proposal.is_none() && state.visible {
                let response = ui.interact(
                    rect,
                    ui.make_persistent_id(("timeline-layer", &layer.id)),
                    egui::Sense::click_and_drag(),
                );
                if response.clicked() {
                    self.layer = index;
                    self.frame = None;
                }
                if response.drag_started() {
                    self.playing = false;
                    self.drag_start = response.interact_pointer_pos().map(|pointer| {
                        // Preserve the exact point grabbed inside the image. Using only
                        // pointer delta makes the layer jump whenever the pointer is not
                        // initially at the image center.
                        let grab_offset = pointer - center;
                        (index, pointer, states[index], grab_offset)
                    });
                }
                if response.dragged() {
                    if let (Some((drag_index, _start_pointer, start_state, grab_offset)), Some(pointer)) =
                        (self.drag_start, response.interact_pointer_pos())
                    {
                        if drag_index == index {
                            let desired_center = pointer - grab_offset;
                            state = position_layer_from_center(
                                start_state,
                                desired_center,
                                canvas.min,
                                layer.source_size,
                                sx,
                                sy,
                            );
                            states[index] = state;
                            self.write_state_at_playhead(index, state);
                        }
                    }
                }
                if response.drag_stopped() {
                    self.drag_start = None;
                }
                // Recalculate geometry from the newly updated state in this same frame.
                // This prevents the preview from visually trailing behind the pointer.
                size = egui::vec2(
                    layer.source_size[0] as f32 * sx,
                    layer.source_size[1] as f32 * sy,
                ) * state.scale;
                center = canvas.min
                    + egui::vec2(
                        (state.x + layer.source_size[0] as f32 * 0.5) * sx,
                        (state.y + layer.source_size[1] as f32 * 0.5) * sy,
                    );
                rect = egui::Rect::from_center_size(center, size);
            }
            if state.visible && state.opacity > 0.0 {
                if let Some(texture) = layer.texture.as_ref() {
                    draw_rotated_texture(
                        &painter,
                        texture,
                        center,
                        size,
                        state.rotation_deg.to_radians(),
                        state.opacity,
                        uv,
                    );
                }
            }
            if is_selected {
                painter.rect_stroke(
                    rect,
                    0.0,
                    egui::Stroke::new(2.0, egui::Color32::from_rgb(70, 170, 255)),
                    egui::StrokeKind::Inside,
                );
                let handle =
                    egui::Rect::from_center_size(rect.right_bottom(), egui::vec2(14.0, 14.0));
                painter.rect_filled(handle, 2.0, egui::Color32::from_rgb(70, 170, 255));
                let resize = ui.interact(
                    handle,
                    ui.make_persistent_id(("timeline-resize", &layer.id)),
                    egui::Sense::drag(),
                );
                if resize.drag_started() {
                    self.playing = false;
                    self.resize_start = resize
                        .interact_pointer_pos()
                        .map(|p| (index, p, states[index].scale));
                }
                if resize.dragged() {
                    if let (Some((ri, start, initial)), Some(pointer)) =
                        (self.resize_start, resize.interact_pointer_pos())
                    {
                        if ri == index {
                            let base = (layer.source_size[0] as f32 * sx).max(1.0);
                            states[index].scale =
                                (initial + (pointer.x - start.x) / base).clamp(0.02, 8.0);
                            self.write_state_at_playhead(index, states[index].clone());
                        }
                    }
                }
                if resize.drag_stopped() {
                    self.resize_start = None;
                }
            }
        }
        if self.layers.iter().all(|l| l.texture.is_none()) {
            painter.text(
                canvas.center(),
                egui::Align2::CENTER_CENTER,
                "没有可预览的图层图片\\n请检查 config/layers.txt 和图片路径",
                egui::FontId::proportional(18.0),
                egui::Color32::LIGHT_RED,
            );
        }
        ui.label(if self.proposal.is_some() {
            format!("候选方案预览 · {} ms（候选模式下不可直接拖动）", time)
        } else {
            format!("当前动画预览 · {} ms", time)
        });
    }

    fn timeline_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("时间轴");
        ui.horizontal(|ui| {
            ui.label("播放头");
            ui.add(egui::Slider::new(&mut self.playhead, 0..=self.doc.duration_ms).suffix(" ms"));
            if ui.button("添加关键帧").clicked() {
                self.add_keyframe();
            }
            if ui.button("删除关键帧").clicked() {
                self.delete_keyframe();
            }
        });
        let duration = self.doc.duration_ms.max(1);
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), egui::Sense::hover());
        let p = ui.painter_at(rect);
        p.line_segment(
            [rect.left_bottom(), rect.right_bottom()],
            egui::Stroke::new(1.0, egui::Color32::GRAY),
        );
        for i in 0..=10 {
            let x = rect.left() + rect.width() * i as f32 / 10.0;
            p.text(
                egui::pos2(x, rect.top()),
                egui::Align2::CENTER_TOP,
                format!("{}s", duration * i / 10 / 1000),
                egui::FontId::proportional(11.0),
                egui::Color32::LIGHT_GRAY,
            );
        }
        let x = rect.left() + rect.width() * self.playhead as f32 / duration as f32;
        p.line_segment(
            [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
            egui::Stroke::new(2.0, egui::Color32::YELLOW),
        );
        for li in 0..self.layers.len() {
            let layer = self.layers[li].clone();
            ui.label(format!("{}  [{}]", layer.name, layer.id));
            let track = self.doc.tracks.iter().find(|t| t.layer_id == layer.id);
            ui.horizontal_wrapped(|ui| {
                if let Some(track) = track {
                    for (ki, key) in track.keyframes.iter().enumerate() {
                        let selected = li == self.layer && self.frame == Some(ki);
                        if ui
                            .selectable_label(selected, format!("◆ {} ms", key.time_ms))
                            .clicked()
                        {
                            self.layer = li;
                            self.frame = Some(ki);
                            self.playhead = key.time_ms;
                        }
                    }
                } else {
                    ui.weak("尚无关键帧");
                }
            });
            ui.separator();
        }
    }
}

fn position_layer_from_center(
    start: LayerState,
    center: egui::Pos2,
    canvas_min: egui::Pos2,
    source_size: [u32; 2],
    scale_x: f32,
    scale_y: f32,
) -> LayerState {
    if !scale_x.is_finite()
        || !scale_y.is_finite()
        || scale_x <= 0.0
        || scale_y <= 0.0
    {
        return start;
    }

    LayerState {
        x: (center.x - canvas_min.x) / scale_x - source_size[0] as f32 * 0.5,
        y: (center.y - canvas_min.y) / scale_y - source_size[1] as f32 * 0.5,
        ..start
    }
}

fn translate_layer_from_pointer(
    start: LayerState,
    pointer_delta: egui::Vec2,
    scale_x: f32,
    scale_y: f32,
) -> LayerState {
    if !scale_x.is_finite() || !scale_y.is_finite() || scale_x <= 0.0 || scale_y <= 0.0 {
        return start;
    }
    LayerState {
        x: start.x + pointer_delta.x / scale_x,
        y: start.y + pointer_delta.y / scale_y,
        ..start
    }
}

fn draw_rotated_texture(
    painter: &egui::Painter,
    texture: &egui::TextureHandle,
    center: egui::Pos2,
    size: egui::Vec2,
    angle: f32,
    opacity: f32,
    uv: egui::Rect,
) {
    if !size.x.is_finite()
        || !size.y.is_finite()
        || size.x <= 0.0
        || size.y <= 0.0
        || !angle.is_finite()
    {
        return;
    }
    let half = size * 0.5;
    let (sin, cos) = angle.sin_cos();
    let rotate = |point: egui::Vec2| {
        egui::vec2(point.x * cos - point.y * sin, point.x * sin + point.y * cos)
    };
    let positions = [
        center + rotate(egui::vec2(-half.x, -half.y)),
        center + rotate(egui::vec2(half.x, -half.y)),
        center + rotate(egui::vec2(half.x, half.y)),
        center + rotate(egui::vec2(-half.x, half.y)),
    ];
    let uvs = [
        uv.left_top(),
        uv.right_top(),
        uv.right_bottom(),
        uv.left_bottom(),
    ];
    let tint = egui::Color32::from_white_alpha((opacity.clamp(0.0, 1.0) * 255.0) as u8);
    let mut mesh = egui::Mesh::with_texture(texture.id());
    for index in 0..4 {
        mesh.vertices.push(egui::epaint::Vertex {
            pos: positions[index],
            uv: uvs[index],
            color: tint,
        });
    }
    mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    painter.add(egui::Shape::mesh(mesh));
}

impl eframe::App for TimelineEditor {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let cache_messages = self.cache_status_rx.as_ref().map(|rx| rx.try_iter().collect::<Vec<_>>()).unwrap_or_default();
        for message in cache_messages {
            if let Some(progress) = message.strip_prefix("CACHE_PROGRESS:") {
                let values = progress.split(':').collect::<Vec<_>>();
                if values.len() == 2 {
                    self.status = format!("正在生成播放缓存：第 {}/{} 帧", values[0], values[1]);
                }
            } else if let Some(done) = message.strip_prefix("CACHE_DONE:") {
                self.cache_status_rx = None;
                if let Some(path) = done.strip_prefix("OK:") {
                    if self.apply_after_cache {
                        let refreshed = notify_desktop_player_refresh();
                        self.status = if refreshed {
                            format!("播放缓存生成完成，桌面播放器已收到应用通知：{path}")
                        } else {
                            format!("缓存已生成，但未找到运行中的桌面播放器；下次启动将使用新配置：{path}")
                        };
                    } else {
                        self.status = format!("播放缓存生成完成：{path}。尚未应用到桌面。");
                    }
                } else if let Some(error) = done.strip_prefix("ERR:") {
                    if self.apply_after_cache {
                        let refreshed = notify_desktop_player_refresh();
                        self.status = if refreshed {
                            format!("缓存生成失败，已通知桌面播放器使用实时合成：{error}")
                        } else {
                            format!("缓存生成失败，且桌面播放器未运行；配置已保存，下次启动会尝试实时合成：{error}")
                        };
                    } else {
                        self.status = format!("动画已保存，但缓存生成失败；尚未应用到桌面：{error}");
                    }
                }
                self.apply_after_cache = false;
            }
        }
        if self.cache_status_rx.is_some() {
            ctx.request_repaint_after(Duration::from_millis(150));
        }
        if self.playing {
            let now = Instant::now();
            let elapsed = now.duration_since(self.last_tick).as_millis() as u64;
            self.last_tick = now;
            self.playhead = self
                .doc
                .timeline_time(self.playhead.saturating_add(elapsed));
            if self.doc.loop_mode == LoopMode::Once && self.playhead >= self.doc.duration_ms {
                self.playing = false;
            }
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        egui::TopBottomPanel::top("timeline-toolbar").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.heading("RustWallpaper · 动画编辑器");
                if ui
                    .button(if self.playing { "暂停" } else { "播放" })
                    .clicked()
                {
                    self.playing = !self.playing;
                    self.last_tick = Instant::now();
                }
                if ui.button("停止").clicked() {
                    self.playing = false;
                    self.playhead = 0;
                }
                if ui.button("保存动画").clicked() {
                    self.save(false);
                }
                if ui.button("应用到桌面").clicked() {
                    self.save(true);
                }
                if ui.button("导入图片").clicked() {
                    self.import_images(ctx);
                }
                if ui.button("导入 JSON").clicked() {
                    self.import_file();
                }
                if ui.button("复制完整 AI 任务").clicked() {
                    self.copy_ai_task(ctx);
                }
            });
            ui.horizontal(|ui| {
                ui.label("时长 ms");
                ui.add(
                    egui::DragValue::new(&mut self.doc.duration_ms)
                        .range(100..=86_400_000)
                        .speed(100),
                );
                ui.label("FPS");
                ui.add(egui::DragValue::new(&mut self.doc.fps).range(1..=120));
                ui.label("循环");
                egui::ComboBox::from_id_salt("loop-mode")
                    .selected_text(format!("{:?}", self.doc.loop_mode))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.doc.loop_mode, LoopMode::Loop, "循环");
                        ui.selectable_value(&mut self.doc.loop_mode, LoopMode::Once, "播放一次");
                        ui.selectable_value(&mut self.doc.loop_mode, LoopMode::PingPong, "往返");
                    });
            });
        });
        egui::SidePanel::left("timeline-layer-list").default_width(285.0).show(ctx, |ui| {
            ui.heading("图层");
            if ui.button("＋ 导入图片").clicked() {
                self.import_images(ctx);
            }
            let layer_count = self.layers.len();
            let mut delete_requested = None;
            for i in 0..layer_count {
                let name = self.layers[i].name.clone();
                let id = self.layers[i].id.clone();
                let state = self.doc.evaluate_layer(
                    &id,
                    self.playhead.min(self.doc.duration_ms),
                    self.layers[i].base,
                );
                ui.push_id(("layer-row", &id), |ui| {
                    ui.horizontal(|ui| {
                        let mut visible = state.visible;
                        if ui.checkbox(&mut visible, "").changed() {
                            let mut updated = state;
                            updated.visible = visible;
                            self.write_state_at_playhead(i, updated);
                        }
                        if ui.selectable_label(self.layer == i, &name).clicked() {
                            self.layer = i;
                            self.frame = None;
                        }
                        if ui.add_enabled(i > 0, egui::Button::new("↑")).clicked() {
                            self.move_layer(i, -1);
                        }
                        if ui.add_enabled(i + 1 < layer_count, egui::Button::new("↓")).clicked() {
                            self.move_layer(i, 1);
                        }
                        if ui.small_button("删除").clicked() {
                            delete_requested = Some(i);
                        }
                    });
                });
                if delete_requested.is_some() {
                    break;
                }
            }
            if let Some(index) = delete_requested {
                self.delete_layer(index);
            }
            ui.separator();
            ui.small("所有图层均可选择、排序和删除；最上层显示在最前方。");
            ui.small("删除图层只会从场景和动画中移除，原图片文件会保留。");
            ui.small("拖动画面中的图层可移动，拖动蓝色角点可缩放。");
        });
        egui::SidePanel::right("timeline-key-properties")
            .default_width(230.0)
            .show(ctx, |ui| {
                ui.heading("关键帧属性");
                let duration_ms = self.doc.duration_ms;
                if let (Some(ti), Some(ki)) = (self.track_index(), self.frame) {
                    if ti < self.doc.tracks.len() && ki < self.doc.tracks[ti].keyframes.len() {
                        let keyframes = &mut self.doc.tracks[ti].keyframes;
                        let min_time = if ki > 0 {
                            keyframes[ki - 1].time_ms.saturating_add(1)
                        } else {
                            0
                        };
                        let max_time = if ki + 1 < keyframes.len() {
                            keyframes[ki + 1].time_ms.saturating_sub(1)
                        } else {
                            duration_ms
                        };
                        let frame = &mut keyframes[ki];
                        ui.add(
                            egui::DragValue::new(&mut frame.time_ms)
                                .range(min_time..=max_time.max(min_time))
                                .speed(10)
                                .prefix("时间 ms "),
                        );
                        frame.time_ms = frame.time_ms.clamp(min_time, max_time.max(min_time));
                        egui::ComboBox::from_id_salt("interpolation")
                            .selected_text(format!("{:?}", frame.interpolation))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut frame.interpolation,
                                    Interpolation::Step,
                                    "阶梯",
                                );
                                ui.selectable_value(
                                    &mut frame.interpolation,
                                    Interpolation::Linear,
                                    "线性",
                                );
                                ui.selectable_value(
                                    &mut frame.interpolation,
                                    Interpolation::EaseInOut,
                                    "缓入缓出",
                                );
                            });
                        let v = &mut frame.values;
                        ui.add(egui::DragValue::new(v.x.get_or_insert(0.0)).prefix("X "));
                        ui.add(egui::DragValue::new(v.y.get_or_insert(0.0)).prefix("Y "));
                        ui.add(
                            egui::DragValue::new(v.scale.get_or_insert(1.0))
                                .speed(0.01)
                                .prefix("缩放 "),
                        );
                        ui.add(
                            egui::Slider::new(v.opacity.get_or_insert(1.0), 0.0..=1.0)
                                .text("透明度"),
                        );
                        ui.add(
                            egui::DragValue::new(v.rotation_deg.get_or_insert(0.0))
                                .prefix("旋转° "),
                        );
                        if let Some(visible) = v.visible.as_mut() {
                            ui.checkbox(visible, "显示图层");
                        } else if ui.button("添加显示状态").clicked() {
                            v.visible = Some(true);
                        }
                    }
                } else {
                    ui.label("在时间轴上选择一个关键帧。");
                }
            });
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
            ui.heading("画面预览");
            self.draw_preview(ui);
            ui.separator();
            self.timeline_ui(ui);
            ui.separator();
            ui.heading("外部 AI 协作（不调用 API）");
            ui.label("复制任务后自行使用 AI。候选 JSON 通过结构校验后，会先显示在上方画布；接受后才替换正式动画。");
            ui.horizontal(|ui| {
                if ui.button("校验方案").clicked() { let s = self.pasted.clone(); self.accept_text(&s); }
                if ui.button("导入文件").clicked() { self.import_file(); }
            });
            ui.add(egui::TextEdit::multiline(&mut self.pasted).desired_rows(5).hint_text("在此粘贴 AI 返回的 JSON"));
            if let Some(candidate) = self.proposal.clone() {
                ui.group(|ui| {
                    ui.label(format!("待审方案：{} 条轨道，{} 个关键帧",
                        candidate.tracks.len(), candidate.tracks.iter().map(|t| t.keyframes.len()).sum::<usize>()));
                    ui.horizontal(|ui| {
                        if ui.button("接受方案").clicked() {
                            self.doc = candidate.clone();
                            self.proposal = None;
                            self.playhead = 0; self.frame = None;
                            self.status = "已接受方案；请检查后保存。".into();
                        }
                        if ui.button("拒绝方案").clicked() { self.proposal = None; self.status = "已拒绝，原动画保持不变。".into(); }
                    });
                });
            }
            });
        });
        egui::TopBottomPanel::bottom("timeline-status").show(ctx, |ui| {
            ui.label(&self.status);
        });
    }
}

/// Notify the separate desktop-player process after a successful editor save.
#[cfg(windows)]
fn notify_desktop_player_refresh() -> bool {
    use crate::system::tray::PLAYER_REFRESH_MESSAGE;
    let title: Vec<u16> = "RustWallpaper - Desktop Wallpaper"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        match FindWindowW(None, PCWSTR(title.as_ptr())) {
            Ok(hwnd) => PostMessageW(
                Some(hwnd),
                PLAYER_REFRESH_MESSAGE,
                WPARAM(0),
                LPARAM(0),
            )
            .is_ok(),
            Err(_) => false,
        }
    }
}

#[cfg(not(windows))]
fn notify_desktop_player_refresh() -> bool {
    false
}

/// Replace a configuration file through a sibling temporary file so the
/// running desktop player never observes a partially-written JSON or manifest.
fn atomic_write(path: &Path, contents: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or_else(|| "配置文件缺少父目录".to_string())?;
    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("config");
    let temporary = parent.join(format!(".{file_name}.{}.tmp", std::process::id()));
    fs::write(&temporary, contents).map_err(|error| {
        format!("写入临时配置文件失败：{error}")
    })?;
    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("替换配置文件失败：{error}"));
    }
    Ok(())
}

fn read_layers(root: &Path, path: &Path) -> Vec<LayerInfo> {
    let Ok(text) = fs::read_to_string(path) else {
        return vec![];
    };
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                return None;
            }
            let f = line.split('|').map(str::trim).collect::<Vec<_>>();
            if f.len() < 5 {
                return None;
            }
            let key = f[0].replace(char::from(92), "/").to_lowercase();
            let id = format!("layer_{:016x}", stable_hash(key.as_bytes()));
            let source = Path::new(f[0]);
            let source = if source.is_absolute() {
                source.to_path_buf()
            } else {
                root.join(source)
            };
            let name = source
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("图片图层")
                .to_string();
            let source_size = image::image_dimensions(&source).unwrap_or((0, 0));
            let base = LayerState {
                x: f[1].parse().unwrap_or(0.0),
                y: f[2].parse().unwrap_or(0.0),
                opacity: f[3].parse::<u8>().unwrap_or(255) as f32 / 255.0,
                visible: matches!(f[4].to_ascii_lowercase().as_str(), "true" | "1" | "yes"),
                scale: f.get(5).and_then(|s| s.parse().ok()).unwrap_or(1.0),
                rotation_deg: 0.0,
            };
            Some(LayerInfo {
                id,
                name,
                path: source,
                base,
                source_size: [source_size.0, source_size.1],
                texture: None,
                load_error: None,
            })
        })
        .collect()
}

fn stable_hash(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325_u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

pub fn run(project_root: Option<PathBuf>) -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1440.0, 1000.0])
            .with_min_inner_size([1100.0, 760.0]),
        ..Default::default()
    };
    eframe::run_native(
        "RustWallpaper - 动画编辑器",
        options,
        Box::new(move |cc| {
            let root = project_root.clone().unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")));
            Ok(Box::new(TimelineEditor::new(cc, root)))
        }),
    )
}