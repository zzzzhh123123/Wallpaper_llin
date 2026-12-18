use std::{fs, path::{Path, PathBuf}, time::{Duration, Instant}};
use eframe::egui;
use rfd::FileDialog;
use crate::animation::{AnimationDocument, Interpolation, Keyframe, KeyframeValues, LayerState, LayerTrack, LoopMode};
use crate::image_decode::load_preview_rgba;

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
    preview_drag: Option<(usize, egui::Vec2)>,
    status: String,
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
        fonts.families.entry(egui::FontFamily::Proportional)
            .or_default().insert(0, "windows_chinese".to_owned());
        fonts.families.entry(egui::FontFamily::Monospace)
            .or_default().insert(0, "windows_chinese".to_owned());
        ctx.set_fonts(fonts);
        return true;
    }
    false
}

impl TimelineEditor {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let has_chinese_font = configure_chinese_font(&cc.egui_ctx);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let mut layers = read_layers(&root, &root.join("config").join("layers.txt"));
        let mut loaded = 0usize;
        let mut image_errors = Vec::new();
        for layer in &mut layers {
            match load_preview_rgba(&layer.path, 1600, 900) {
                Ok((width, height, pixels)) => {
                    let image = egui::ColorImage::from_rgba_unmultiplied(
                        [width as usize, height as usize], &pixels);
                    layer.texture = Some(cc.egui_ctx.load_texture(
                        layer.name.clone(), image, egui::TextureOptions::LINEAR));
                    loaded += 1;
                }
                Err(error) => {
                    layer.load_error = Some(error.clone());
                    image_errors.push(format!("{}：{}", layer.name, error));
                }
            }
        }
        let path = root.join("config").join("animation.json");
        let doc = fs::read_to_string(path).ok()
            .and_then(|s| AnimationDocument::from_json(&s).ok())
            .unwrap_or_default();
        let mut style = (*cc.egui_ctx.style()).clone();
        style.visuals = egui::Visuals::dark();
        cc.egui_ctx.set_style(style);
        let mut status = if has_chinese_font {
            format!("中文字体已加载。已载入 {loaded}/{} 个图层预览。", layers.len())
        } else {
            format!("未找到 Windows 中文字体。已载入 {loaded}/{} 个图层预览。", layers.len())
        };
        if !image_errors.is_empty() { status.push_str(&format!(" 图片读取问题：{}", image_errors.join("；"))); }
        else if layers.is_empty() { status.push_str("请检查 config/layers.txt 是否配置了图层。"); }
        Self { root, layers, doc, proposal: None, pasted: String::new(), layer: 0,
            frame: None, playhead: 0, playing: false, last_tick: Instant::now(), preview_drag: None, status }
    }

    fn selected_id(&self) -> Option<String> { self.layers.get(self.layer).map(|l| l.id.clone()) }

    fn track_index(&self) -> Option<usize> {
        let id = self.selected_id()?;
        self.doc.tracks.iter().position(|t| t.layer_id == id)
    }

    fn add_keyframe(&mut self) {
        let Some(layer) = self.layers.get(self.layer).cloned() else {
            self.status = "当前没有可编辑图层。".into(); return;
        };
        let time = self.playhead.min(self.doc.duration_ms);
        let ti = match self.doc.tracks.iter().position(|t| t.layer_id == layer.id) {
            Some(i) => i,
            None => { self.doc.tracks.push(LayerTrack { layer_id: layer.id.clone(), keyframes: vec![] }); self.doc.tracks.len()-1 }
        };
        let values = KeyframeValues {
            x: Some(layer.base.x), y: Some(layer.base.y), scale: Some(layer.base.scale),
            opacity: Some(layer.base.opacity), rotation_deg: Some(0.0), visible: Some(layer.base.visible)
        };
        let track = &mut self.doc.tracks[ti];
        if let Some(i) = track.keyframes.iter().position(|k| k.time_ms == time) {
            track.keyframes[i].values = values; self.frame = Some(i);
        } else {
            let k = Keyframe { time_ms: time, interpolation: Interpolation::EaseInOut, values };
            let i = track.keyframes.partition_point(|k| k.time_ms < time);
            track.keyframes.insert(i, k); self.frame = Some(i);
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

    fn save(&mut self) {
        match self.doc.to_json() {
            Ok(json) => {
                let path = self.root.join("config").join("animation.json");
                let result = fs::create_dir_all(path.parent().unwrap())
                    .and_then(|_| fs::write(&path, json));
                self.status = match result { Ok(()) => format!("已保存：{}", path.display()), Err(e) => format!("保存失败：{e}") };
            }
            Err(e) => self.status = format!("动画校验失败，未保存：{e}"),
        }
    }

    fn accept_text(&mut self, text: &str) {
        let clean = text.trim().trim_start_matches("```json")
            .trim_start_matches("```").trim_end_matches("```").trim();
        match AnimationDocument::from_json(clean) {
            Ok(candidate) => {
                if let Some(bad) = candidate.tracks.iter().find(|t| !self.layers.iter().any(|l| l.id == t.layer_id)) {
                    self.status = format!("未知图层 ID：{}。原动画未改变。", bad.layer_id);
                    self.proposal = None;
                } else {
                    self.proposal = Some(candidate);
                    self.status = "方案通过结构校验。请检查轨道和关键帧摘要，再接受或拒绝。".into();
                }
            }
            Err(e) => { self.proposal = None; self.status = format!("JSON 校验失败，原动画未改变：{e}"); }
        }
    }

    fn import_file(&mut self) {
        if let Some(path) = FileDialog::new().add_filter("动画 JSON", &["json"]).pick_file() {
            match fs::read_to_string(path) {
                Ok(s) => self.accept_text(&s),
                Err(e) => self.status = format!("读取失败：{e}"),
            }
        }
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
            self.doc.duration_ms, self.doc.fps, self.doc.loop_mode, layer_json,
            self.doc.to_json().unwrap_or_else(|_| "{}".into()));
        ctx.copy_text(task);
        self.status = "任务已复制。请自行打开任意 AI，将内容粘贴给它；本软件不会连接 AI。".into();
    }


    fn set_preview_transform(
        &mut self,
        layer_index: usize,
        x: f32,
        y: f32,
        scale: f32,
        current: LayerState,
    ) {
        let Some(layer) = self.layers.get(layer_index) else { return };
        let layer_id = layer.id.clone();
        let target_duration = self.proposal.as_ref()
            .map_or(self.doc.duration_ms, |document| document.duration_ms);
        let time = self.playhead.min(target_duration);
        let values = KeyframeValues {
            x: Some(x),
            y: Some(y),
            scale: Some(scale.clamp(0.02, 8.0)),
            opacity: Some(current.opacity),
            rotation_deg: Some(current.rotation_deg),
            visible: Some(current.visible),
        };

        // When an AI proposal is being previewed, edit that proposal rather
        // than silently changing the accepted document underneath it.
        let target_doc = match self.proposal.as_mut() {
            Some(document) => document,
            None => &mut self.doc,
        };
        let track_index = match target_doc.tracks.iter().position(|track| track.layer_id == layer_id) {
            Some(index) => index,
            None => {
                target_doc.tracks.push(LayerTrack { layer_id, keyframes: Vec::new() });
                target_doc.tracks.len() - 1
            }
        };
        let track = &mut target_doc.tracks[track_index];
        let key_index = if let Some(index) = track.keyframes.iter().position(|key| key.time_ms == time) {
            track.keyframes[index].values.x = values.x;
            track.keyframes[index].values.y = values.y;
            track.keyframes[index].values.scale = values.scale;
            track.keyframes[index].values.opacity = values.opacity;
            track.keyframes[index].values.rotation_deg = values.rotation_deg;
            track.keyframes[index].values.visible = values.visible;
            index
        } else {
            let key = Keyframe {
                time_ms: time,
                interpolation: Interpolation::EaseInOut,
                values,
            };
            let index = track.keyframes.partition_point(|key| key.time_ms < time);
            track.keyframes.insert(index, key);
            index
        };
        self.layer = layer_index;
        self.frame = Some(key_index);
        self.status = format!("已更新图层位置/缩放，并写入 {time} ms 关键帧。");
    }

    fn draw_preview(&mut self, ui: &mut egui::Ui) {
        // Own a snapshot so pointer interaction can safely update self.doc or
        // self.proposal while this frame is being drawn.
        let preview_doc = self.proposal.clone().unwrap_or_else(|| self.doc.clone());
        let width = ui.available_width().max(240.0).min(900.0);
        let height = width * 9.0 / 16.0;
        let (canvas, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
        let painter = ui.painter_at(canvas);
        painter.rect_filled(canvas, 3.0, egui::Color32::from_rgb(28, 31, 38));
        painter.rect_stroke(canvas, 3.0,
            egui::Stroke::new(1.0, egui::Color32::from_gray(95)),
            egui::StrokeKind::Inside);

        let scale_x = canvas.width() / 1920.0;
        let scale_y = canvas.height() / 1080.0;
        let time = self.playhead.min(preview_doc.duration_ms);

        // Register hit targets in layer order so the visually uppermost layer
        // receives the mouse first. The background can also be repositioned.
        for index in 0..self.layers.len() {
            let layer = self.layers[index].clone();
            let Some(texture) = layer.texture.as_ref() else { continue };
            let state = preview_doc.evaluate_layer(&layer.id, time, layer.base);
            if !state.visible || state.opacity <= 0.0 { continue; }

            let (size, center, uv) = if index == 0 {
                let source_aspect = layer.source_size[0].max(1) as f32
                    / layer.source_size[1].max(1) as f32;
                let canvas_aspect = 1920.0 / 1080.0;
                let uv = if source_aspect > canvas_aspect {
                    let visible = canvas_aspect / source_aspect;
                    let left = (1.0 - visible) * 0.5;
                    egui::Rect::from_min_max(egui::pos2(left, 0.0), egui::pos2(left + visible, 1.0))
                } else {
                    let visible = source_aspect / canvas_aspect;
                    let top = (1.0 - visible) * 0.5;
                    egui::Rect::from_min_max(egui::pos2(0.0, top), egui::pos2(1.0, top + visible))
                };
                (canvas.size() * state.scale,
                    canvas.center() + egui::vec2(state.x * scale_x, state.y * scale_y), uv)
            } else {
                let source_width = layer.source_size[0] as f32;
                let source_height = layer.source_size[1] as f32;
                (egui::vec2(source_width * scale_x, source_height * scale_y) * state.scale,
                    canvas.min + egui::vec2(
                        (state.x + source_width * 0.5) * scale_x,
                        (state.y + source_height * 0.5) * scale_y),
                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)))
            };
            let rect = egui::Rect::from_center_size(center, size);
            let response = ui.interact(
                rect,
                ui.make_persistent_id(("timeline-preview-layer", index)),
                egui::Sense::click_and_drag(),
            );

            if response.clicked() {
                self.layer = index;
                self.frame = None;
            }

            if response.drag_started() {
                self.preview_drag = response.interact_pointer_pos()
                    .map(|pointer| (index, pointer - rect.min));
                self.layer = index;
            }
            if response.dragged() {
                if let (Some((dragged_index, offset)), Some(pointer)) =
                    (self.preview_drag, response.interact_pointer_pos())
                {
                    if dragged_index == index {
                        let new_min = pointer - offset;
                        let new_center = new_min + rect.size() * 0.5;
                        let (new_x, new_y) = if index == 0 {
                            (
                                (new_center.x - canvas.center().x) / scale_x,
                                (new_center.y - canvas.center().y) / scale_y,
                            )
                        } else {
                            (
                                (new_center.x - canvas.min.x) / scale_x - layer.source_size[0] as f32 * 0.5,
                                (new_center.y - canvas.min.y) / scale_y - layer.source_size[1] as f32 * 0.5,
                            )
                        };
                        self.set_preview_transform(index, new_x, new_y, state.scale, state);
                        ui.ctx().request_repaint();
                    }
                }
            }
            if response.drag_stopped() {
                self.preview_drag = None;
            }

            // Mouse wheel scales the hovered image layer, not the preview canvas.
            // This writes a keyframe at the playhead and leaves the source image untouched.
            if response.hovered() {
                let scroll_y = ui.input(|input| input.raw_scroll_delta.y);
                if scroll_y.abs() > 0.0 {
                    let factor = (scroll_y / 120.0 * 0.12).exp();
                    let new_scale = (state.scale * factor).clamp(0.02, 8.0);
                    if (new_scale - state.scale).abs() > f32::EPSILON {
                        self.set_preview_transform(index, state.x, state.y, new_scale, state);
                        ui.ctx().request_repaint();
                    }
                }
            }

            draw_rotated_texture(&painter, texture, center, size,
                state.rotation_deg.to_radians(), state.opacity, uv);

            if self.layer == index {
                painter.rect_stroke(
                    rect,
                    0.0,
                    egui::Stroke::new(1.5, egui::Color32::from_rgb(80, 190, 255)),
                    egui::StrokeKind::Inside,
                );
                let handle = egui::Rect::from_center_size(
                    rect.right_bottom(),
                    egui::vec2(12.0, 12.0),
                );
                painter.rect_filled(handle, 2.0, egui::Color32::from_rgb(80, 190, 255));
            }
        }

        if self.layers.iter().all(|layer| layer.texture.is_none()) {
            painter.text(canvas.center(), egui::Align2::CENTER_CENTER,
                "没有可预览的图层图片\n请检查 config/layers.txt 和图片路径",
                egui::FontId::proportional(18.0), egui::Color32::LIGHT_RED);
        }
        let label = if self.proposal.is_some() {
            format!("候选方案预览 · {} ms", time)
        } else {
            format!("当前动画预览 · {} ms", time)
        };
        ui.label(label);
        ui.small("操作：鼠标左键拖动图片调整位置；将鼠标放在图片上滚动滚轮调整图层大小。调整会写入当前播放头的关键帧。");
    }

    fn timeline_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("时间轴");
        ui.horizontal(|ui| {
            ui.label("播放头");
            ui.add(egui::Slider::new(&mut self.playhead, 0..=self.doc.duration_ms).suffix(" ms"));
            if ui.button("添加关键帧").clicked() { self.add_keyframe(); }
            if ui.button("删除关键帧").clicked() { self.delete_keyframe(); }
        });
        let duration = self.doc.duration_ms.max(1);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), egui::Sense::hover());
        let p = ui.painter_at(rect);
        p.line_segment([rect.left_bottom(), rect.right_bottom()], egui::Stroke::new(1.0, egui::Color32::GRAY));
        for i in 0..=10 {
            let x = rect.left() + rect.width() * i as f32 / 10.0;
            p.text(egui::pos2(x, rect.top()), egui::Align2::CENTER_TOP,
                format!("{}s", duration * i / 10 / 1000), egui::FontId::proportional(11.0), egui::Color32::LIGHT_GRAY);
        }
        let x = rect.left() + rect.width() * self.playhead as f32 / duration as f32;
        p.line_segment([egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
            egui::Stroke::new(2.0, egui::Color32::YELLOW));
        for li in 0..self.layers.len() {
            let layer = self.layers[li].clone();
            ui.label(format!("{}  [{}]", layer.name, layer.id));
            let track = self.doc.tracks.iter().find(|t| t.layer_id == layer.id);
            ui.horizontal_wrapped(|ui| {
                if let Some(track) = track {
                    for (ki, key) in track.keyframes.iter().enumerate() {
                        let selected = li == self.layer && self.frame == Some(ki);
                        if ui.selectable_label(selected, format!("◆ {} ms", key.time_ms)).clicked() {
                            self.layer = li; self.frame = Some(ki); self.playhead = key.time_ms;
                        }
                    }
                } else { ui.weak("尚无关键帧"); }
            });
            ui.separator();
        }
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
    if !size.x.is_finite() || !size.y.is_finite() || size.x <= 0.0 || size.y <= 0.0
        || !angle.is_finite() { return; }
    let half = size * 0.5;
    let (sin, cos) = angle.sin_cos();
    let rotate = |point: egui::Vec2| egui::vec2(
        point.x * cos - point.y * sin, point.x * sin + point.y * cos);
    let positions = [
        center + rotate(egui::vec2(-half.x, -half.y)),
        center + rotate(egui::vec2(half.x, -half.y)),
        center + rotate(egui::vec2(half.x, half.y)),
        center + rotate(egui::vec2(-half.x, half.y)),
    ];
    let uvs = [uv.left_top(), uv.right_top(), uv.right_bottom(), uv.left_bottom()];
    let tint = egui::Color32::from_white_alpha((opacity.clamp(0.0, 1.0) * 255.0) as u8);
    let mut mesh = egui::Mesh::with_texture(texture.id());
    for index in 0..4 {
        mesh.vertices.push(egui::epaint::Vertex {
            pos: positions[index], uv: uvs[index], color: tint,
        });
    }
    mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    painter.add(egui::Shape::mesh(mesh));
}

impl eframe::App for TimelineEditor {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if self.playing {
            let now = Instant::now();
            let elapsed = now.duration_since(self.last_tick).as_millis() as u64;
            self.last_tick = now;
            self.playhead = self.doc.timeline_time(self.playhead.saturating_add(elapsed));
            if self.doc.loop_mode == LoopMode::Once && self.playhead >= self.doc.duration_ms { self.playing = false; }
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        egui::TopBottomPanel::top("timeline-toolbar").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.heading("RustWallpaper · 时间轴");
                if ui.button(if self.playing { "暂停" } else { "播放" }).clicked() { self.playing = !self.playing; self.last_tick = Instant::now(); }
                if ui.button("停止").clicked() { self.playing = false; self.playhead = 0; }
                if ui.button("保存动画").clicked() { self.save(); }
                if ui.button("导入 JSON").clicked() { self.import_file(); }
                if ui.button("复制完整 AI 任务").clicked() { self.copy_ai_task(ctx); }
            });
            ui.horizontal(|ui| {
                ui.label("时长 ms"); ui.add(egui::DragValue::new(&mut self.doc.duration_ms).range(100..=86_400_000).speed(100));
                ui.label("FPS"); ui.add(egui::DragValue::new(&mut self.doc.fps).range(1..=120));
                ui.label("循环");
                egui::ComboBox::from_id_salt("loop-mode").selected_text(format!("{:?}", self.doc.loop_mode)).show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.doc.loop_mode, LoopMode::Loop, "循环");
                    ui.selectable_value(&mut self.doc.loop_mode, LoopMode::Once, "播放一次");
                    ui.selectable_value(&mut self.doc.loop_mode, LoopMode::PingPong, "往返");
                });
            });
        });
        egui::SidePanel::left("timeline-layer-list").show(ctx, |ui| {
            ui.heading("图层");
            for i in 0..self.layers.len() {
                let name = self.layers[i].name.clone();
                if ui.selectable_label(self.layer == i, &name).clicked() { self.layer = i; self.frame = None; }
            }
            ui.separator();
            ui.small("图层 ID 由相对路径生成；重命名或移动图片会改变 ID。");
        });
        egui::SidePanel::right("timeline-key-properties").default_width(230.0).show(ctx, |ui| {
            ui.heading("关键帧属性");
            let duration_ms = self.doc.duration_ms;
            if let (Some(ti), Some(ki)) = (self.track_index(), self.frame) {
                if ti < self.doc.tracks.len() && ki < self.doc.tracks[ti].keyframes.len() {
                    let keyframes = &mut self.doc.tracks[ti].keyframes;
                    let min_time = if ki > 0 { keyframes[ki - 1].time_ms.saturating_add(1) } else { 0 };
                    let max_time = if ki + 1 < keyframes.len() { keyframes[ki + 1].time_ms.saturating_sub(1) } else { duration_ms };
                    let frame = &mut keyframes[ki];
                    ui.add(egui::DragValue::new(&mut frame.time_ms)
                        .range(min_time..=max_time.max(min_time))
                        .speed(10).prefix("时间 ms "));
                    frame.time_ms = frame.time_ms.clamp(min_time, max_time.max(min_time));
                    egui::ComboBox::from_id_salt("interpolation").selected_text(format!("{:?}", frame.interpolation)).show_ui(ui, |ui| {
                        ui.selectable_value(&mut frame.interpolation, Interpolation::Step, "阶梯");
                        ui.selectable_value(&mut frame.interpolation, Interpolation::Linear, "线性");
                        ui.selectable_value(&mut frame.interpolation, Interpolation::EaseInOut, "缓入缓出");
                    });
                    let v = &mut frame.values;
                    ui.add(egui::DragValue::new(v.x.get_or_insert(0.0)).prefix("X "));
                    ui.add(egui::DragValue::new(v.y.get_or_insert(0.0)).prefix("Y "));
                    ui.add(egui::DragValue::new(v.scale.get_or_insert(1.0)).speed(0.01).prefix("缩放 "));
                    ui.add(egui::Slider::new(v.opacity.get_or_insert(1.0), 0.0..=1.0).text("透明度"));
                    ui.add(egui::DragValue::new(v.rotation_deg.get_or_insert(0.0)).prefix("旋转° "));
                    if let Some(visible) = v.visible.as_mut() { ui.checkbox(visible, "显示图层"); }
                    else if ui.button("添加显示状态").clicked() { v.visible = Some(true); }
                }
            } else { ui.label("在时间轴上选择一个关键帧。"); }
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
        egui::TopBottomPanel::bottom("timeline-status").show(ctx, |ui| { ui.label(&self.status); });
    }
}

fn read_layers(root: &Path, path: &Path) -> Vec<LayerInfo> {
    let Ok(text) = fs::read_to_string(path) else { return vec![] };
    text.lines().filter_map(|line| {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') { return None; }
        let f = line.split('|').map(str::trim).collect::<Vec<_>>();
        if f.len() < 5 { return None; }
        let key = f[0].replace(char::from(92), "/").to_lowercase();
        let id = format!("layer_{:016x}", stable_hash(key.as_bytes()));
        let source = Path::new(f[0]);
        let source = if source.is_absolute() { source.to_path_buf() } else { root.join(source) };
        let name = source.file_name().and_then(|s| s.to_str()).unwrap_or("图片图层").to_string();
        let source_size = image::image_dimensions(&source).unwrap_or((0, 0));
        let base = LayerState {
            x: f[1].parse().unwrap_or(0.0), y: f[2].parse().unwrap_or(0.0),
            opacity: f[3].parse::<u8>().unwrap_or(255) as f32 / 255.0,
            visible: matches!(f[4].to_ascii_lowercase().as_str(), "true" | "1" | "yes"),
            scale: f.get(5).and_then(|s| s.parse().ok()).unwrap_or(1.0), rotation_deg: 0.0,
        };
        Some(LayerInfo { id, name, path: source, base,
            source_size: [source_size.0, source_size.1], texture: None, load_error: None })
    }).collect()
}

fn stable_hash(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325_u64;
    for byte in bytes { hash ^= u64::from(*byte); hash = hash.wrapping_mul(0x100000001b3); }
    hash
}

pub fn run() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1440.0, 1000.0]).with_min_inner_size([1100.0, 760.0]),
        ..Default::default()
    };
    eframe::run_native("RustWallpaper - 时间轴与 AI 协作", options,
        Box::new(|cc| Ok(Box::new(TimelineEditor::new(cc)))))
}
