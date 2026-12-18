pub(crate) mod image_preview;

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command},
};

use eframe::egui;
use egui::{Color32, Pos2, Rect, Sense, Stroke, Vec2};
use rfd::FileDialog;

use crate::scene::{ImageLayer, ImageScene};

const DESIGN_WIDTH: f32 = 1920.0;
const DESIGN_HEIGHT: f32 = 1080.0;

struct EditorLayer {
    source: PathBuf,
    x: i64,
    y: i64,
    scale: f32,
    opacity: u8,
    visible: bool,
    source_size: [u32; 2],
    texture: Option<egui::TextureHandle>,
}

impl EditorLayer {
    fn from_layer(layer: ImageLayer) -> Result<Self, String> {
        let (width, height) = image::image_dimensions(&layer.source)
            .map_err(|error| format!("无法读取图片尺寸 {}：{error}", layer.source.display()))?;
        Ok(Self {
            source: layer.source,
            x: layer.x,
            y: layer.y,
            scale: layer.scale,
            opacity: layer.opacity,
            visible: layer.visible,
            source_size: [width, height],
            texture: None,
        })
    }

    fn load_texture(&mut self, ctx: &egui::Context) -> Result<(), String> {
        if self.texture.is_some() {
            return Ok(());
        }

        // WIC scales during decoding, so very large source images do not need
        // a full-resolution RGBA allocation just to display a small preview.
        // The original file remains untouched and is used by the wallpaper renderer.
        let (width, height, pixels) =
            image_preview::load_preview_rgba(&self.source, 1600, 900)?;
        let size = [width as usize, height as usize];
        let color_image = egui::ColorImage::from_rgba_unmultiplied(size, &pixels);
        self.texture = Some(ctx.load_texture(
            self.source
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("wallpaper-layer"),
            color_image,
            egui::TextureOptions::LINEAR,
        ));
        Ok(())
    }
}


fn background_uv(source_size: [u32; 2], target_size: Vec2) -> Rect {
    let source_aspect = source_size[0] as f32 / source_size[1].max(1) as f32;
    let target_aspect = target_size.x / target_size.y.max(1.0);
    if source_aspect > target_aspect {
        let visible_width = (target_aspect / source_aspect).clamp(0.0, 1.0);
        let left = (1.0 - visible_width) * 0.5;
        Rect::from_min_max(Pos2::new(left, 0.0), Pos2::new(left + visible_width, 1.0))
    } else {
        let visible_height = (source_aspect / target_aspect).clamp(0.0, 1.0);
        let top = (1.0 - visible_height) * 0.5;
        Rect::from_min_max(Pos2::new(0.0, top), Pos2::new(1.0, top + visible_height))
    }
}

pub struct WallpaperEditor {
    project_root: PathBuf,
    layers: Vec<EditorLayer>,
    selected: Option<usize>,
    status: String,
    show_grid: bool,
    // Offset from the grabbed point to the image's top-left corner, in canvas points.
    drag_offset: Option<(usize, Vec2)>,
    wallpaper_process: Option<Child>,
}

fn configure_chinese_font(ctx: &egui::Context) -> bool {
    // Prefer fonts already installed with Windows. This avoids relying on the
    // limited Latin-only fonts bundled by egui and keeps the repository free
    // of redistributing system fonts.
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
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };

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

impl WallpaperEditor {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let has_chinese_font = configure_chinese_font(&cc.egui_ctx);
        let project_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let manifest = project_root.join("config").join("layers.txt");
        let mut layers = Vec::new();

        if manifest.exists() {
            match ImageScene::from_manifest(1920, 1080, &manifest, &project_root) {
                Ok(scene) => {
                    for layer in scene.layers {
                        match EditorLayer::from_layer(layer) {
                            Ok(layer) => layers.push(layer),
                            Err(error) => eprintln!("{error}"),
                        }
                    }
                }
                Err(error) => eprintln!("读取图层配置失败：{error}"),
            }
        }

        if layers.is_empty() {
            let background = project_root.join("assets").join("wallpaper").join("image.png");
            if background.exists() {
                if let Ok(layer) = EditorLayer::from_layer(ImageLayer::new(background)) {
                    layers.push(layer);
                }
            }
        }

        let mut style = (*cc.egui_ctx.style()).clone();
        style.visuals = egui::Visuals::dark();
        cc.egui_ctx.set_style(style);

        Self {
            project_root,
            selected: if layers.is_empty() { None } else { Some(0) },
            layers,
            status: if has_chinese_font {
                "中文字体已加载。把图片拖到窗口，或点击“导入图片”开始编辑。".to_string()
            } else {
                "未找到可用的中文字体，请确认 Windows 已安装简体中文字体。".to_string()
            },
            show_grid: false,
            drag_offset: None,
            wallpaper_process: None,
        }
    }

    fn add_image(&mut self, path: PathBuf) {
        if !path.is_file() {
            self.status = format!("文件不存在：{}", path.display());
            return;
        }

        let (width, height) = match image::image_dimensions(&path) {
            Ok(size) => size,
            Err(error) => {
                self.status = format!("无法读取图片：{error}");
                return;
            }
        };

        let fit = (DESIGN_WIDTH / width as f32)
            .min(DESIGN_HEIGHT / height as f32)
            .min(1.0);
        let x = ((DESIGN_WIDTH - width as f32 * fit) * 0.5).round() as i64;
        let y = ((DESIGN_HEIGHT - height as f32 * fit) * 0.5).round() as i64;

        let layer = ImageLayer::new(path.clone())
            .with_position(x, y)
            .with_scale(fit);
        match EditorLayer::from_layer(layer) {
            Ok(layer) => {
                self.layers.push(layer);
                self.selected = Some(self.layers.len() - 1);
                self.status = format!("已添加图层：{}", path.display());
            }
            Err(error) => self.status = error,
        }
    }

    fn import_dialog(&mut self) {
        if let Some(path) = FileDialog::new()
            .add_filter("图片文件", &["png", "jpg", "jpeg", "bmp"])
            .pick_file()
        {
            self.add_image(path);
        }
    }

    fn save(&mut self) -> Result<(), String> {
        let config_dir = self.project_root.join("config");
        fs::create_dir_all(&config_dir)
            .map_err(|error| format!("无法创建配置目录：{error}"))?;

        let mut output = String::from(
            "# RustWallpaper layer manifest\n# path|x|y|opacity|visible|scale\n",
        );

        for layer in &self.layers {
            let path = layer
                .source
                .strip_prefix(&self.project_root)
                .map(Path::to_path_buf)
                .unwrap_or_else(|_| layer.source.clone());
            let path = path.to_string_lossy();
            if path.contains('|') {
                return Err(format!("图片路径包含不支持的字符 |：{path}"));
            }
            output.push_str(&format!(
                "{}|{}|{}|{}|{}|{:.4}\n",
                path,
                layer.x,
                layer.y,
                layer.opacity,
                layer.visible,
                layer.scale
            ));
        }

        fs::write(config_dir.join("layers.txt"), output)
            .map_err(|error| format!("保存图层配置失败：{error}"))?;
        self.status = "项目已保存到 config/layers.txt。".to_string();
        Ok(())
    }

    fn apply_to_desktop(&mut self, ctx: &egui::Context) {
        if let Err(error) = self.save() {
            self.status = error;
            return;
        }

        // Restart only the renderer process created by this editor so newly
        // saved visibility, positions, scales and layer order take effect.
        // The editor itself is never closed by this action.
        if let Some(mut process) = self.wallpaper_process.take() {
            match process.try_wait() {
                Ok(None) => {
                    if let Err(error) = process.kill() {
                        self.status = format!("配置已保存，但无法重启旧壁纸进程：{error}");
                        self.wallpaper_process = Some(process);
                        return;
                    }
                    let _ = process.wait();
                }
                Ok(Some(_)) => {}
                Err(error) => {
                    self.status = format!("检查旧壁纸进程失败：{error}");
                    self.wallpaper_process = Some(process);
                    return;
                }
            }
        }

        match std::env::current_exe() {
            Ok(executable) => match Command::new(executable).spawn() {
                Ok(process) => {
                    self.wallpaper_process = Some(process);
                    // Bring the editor back to the foreground after the
                    // renderer attaches its child window to the desktop host.
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    self.status = "已重新应用桌面壁纸；编辑器保持打开。".to_string();
                }
                Err(error) => self.status = format!("配置已保存，但启动壁纸失败：{error}"),
            },
            Err(error) => self.status = format!("无法定位程序文件：{error}"),
        }
    }

    fn draw_canvas(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let available = ui.available_size();
        let width = available.x.max(320.0);
        let height = (width * 9.0 / 16.0).min(available.y.max(180.0));
        let canvas_size = Vec2::new(width, height);
        let (canvas_rect, _) = ui.allocate_exact_size(canvas_size, Sense::hover());
        let painter = ui.painter_at(canvas_rect);
        painter.rect_filled(canvas_rect, 4.0, Color32::from_rgb(20, 24, 31));

        let scale = (canvas_rect.width() / DESIGN_WIDTH)
            .min(canvas_rect.height() / DESIGN_HEIGHT);
        let scene_size = Vec2::new(DESIGN_WIDTH * scale, DESIGN_HEIGHT * scale);
        let origin = canvas_rect.min + (canvas_rect.size() - scene_size) * 0.5;
        let scene_rect = Rect::from_min_size(origin, scene_size);
        painter.rect_filled(scene_rect, 0.0, Color32::from_rgb(38, 44, 54));

        for index in 0..self.layers.len() {
            if !self.layers[index].visible {
                continue;
            }

            if let Err(error) = self.layers[index].load_texture(ctx) {
                self.status = error;
                continue;
            }

            // The first manifest entry is the designated background layer.
            // Hiding it must not promote another image to full-screen background.
            let is_background = index == 0;
            let other_bounds: Vec<(usize, f32, f32, f32, f32, bool)> = self.layers
                .iter()
                .enumerate()
                .map(|(other_index, item)| (
                    other_index,
                    item.x as f32,
                    item.y as f32,
                    item.source_size[0] as f32 * item.scale,
                    item.source_size[1] as f32 * item.scale,
                    item.visible,
                ))
                .collect();
            let layer = &mut self.layers[index];
            let image_size = if is_background {
                scene_size
            } else {
                Vec2::new(
                    layer.source_size[0] as f32 * scale * layer.scale,
                    layer.source_size[1] as f32 * scale * layer.scale,
                )
            };
            let mut image_pos = if is_background {
                origin
            } else {
                origin + Vec2::new(layer.x as f32 * scale, layer.y as f32 * scale)
            };
            let mut image_rect = Rect::from_min_size(image_pos, image_size);
            let response = ui.interact(
                image_rect,
                ui.make_persistent_id(("wallpaper-layer", index)),
                Sense::click_and_drag(),
            );

            if response.clicked() {
                self.selected = Some(index);
            }

            // Remember exactly where the pointer grabbed the image. Position
            // the image from that anchor on every frame instead of accumulating
            // frame deltas, which can drift or feel detached from the pointer.
            if response.drag_started() && !is_background {
                self.drag_offset = response
                    .interact_pointer_pos()
                    .map(|pointer| (index, pointer - image_rect.min));
            }
            if response.dragged() && !is_background {
                if let (Some((dragged_index, offset)), Some(pointer)) =
                    (self.drag_offset, response.interact_pointer_pos())
                {
                    if dragged_index == index {
                        image_pos = pointer - offset;
                        let proposed_x = ((image_pos.x - origin.x) / scale).round() as i64;
                        let proposed_y = ((image_pos.y - origin.y) / scale).round() as i64;

                        // Calculate edge snapping against a snapshot of the other
                        // visible layers, avoiding overlapping mutable borrows.
                        let moving_width = layer.source_size[0] as f32 * layer.scale;
                        let moving_height = layer.source_size[1] as f32 * layer.scale;
                        let mut snap_x = proposed_x as f32;
                        let mut snap_y = proposed_y as f32;
                        let mut best_x = 20.0_f32;
                        let mut best_y = 20.0_f32;
                        for (other_index, other_x, other_y, other_w, other_h, visible) in &other_bounds {
                            // The background is a full-canvas crop, not a normal
                            // movable layer and therefore is not a snap target.
                            if *other_index == 0 || *other_index == index || !visible {
                                continue;
                            }

                            let vertical_overlap =
                                (proposed_y as f32) < *other_y + *other_h
                                && proposed_y as f32 + moving_height > *other_y;
                            if vertical_overlap {
                                for candidate in [
                                    *other_x,
                                    *other_x + *other_w,
                                    *other_x - moving_width,
                                    *other_x + *other_w - moving_width,
                                ] {
                                    let distance = (candidate - snap_x).abs();
                                    if distance < best_x {
                                        best_x = distance;
                                        snap_x = candidate;
                                    }
                                }
                            }

                            let horizontal_overlap =
                                (proposed_x as f32) < *other_x + *other_w
                                && proposed_x as f32 + moving_width > *other_x;
                            if horizontal_overlap {
                                for candidate in [
                                    *other_y,
                                    *other_y + *other_h,
                                    *other_y - moving_height,
                                    *other_y + *other_h - moving_height,
                                ] {
                                    let distance = (candidate - snap_y).abs();
                                    if distance < best_y {
                                        best_y = distance;
                                        snap_y = candidate;
                                    }
                                }
                            }
                        }
                        layer.x = if best_x < 20.0 { snap_x.round() as i64 } else { proposed_x };
                        layer.y = if best_y < 20.0 { snap_y.round() as i64 } else { proposed_y };
                        image_pos = origin + Vec2::new(
                            layer.x as f32 * scale,
                            layer.y as f32 * scale,
                        );
                        image_rect = Rect::from_min_size(image_pos, image_size);
                    }
                }
            }
            if response.drag_stopped() {
                self.drag_offset = None;
            }

            if let Some(texture) = &layer.texture {
                let uv = if is_background {
                    background_uv(layer.source_size, scene_size)
                } else {
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))
                };
                painter.image(
                    texture.id(),
                    image_rect,
                    uv,
                    Color32::from_white_alpha(layer.opacity),
                );
            }

            if self.selected == Some(index) {
                painter.rect_stroke(
                    image_rect,
                    0.0,
                    Stroke::new(2.0_f32, Color32::from_rgb(70, 170, 255)),
                    egui::StrokeKind::Inside,
                );

                if !is_background {
                    let handle = Rect::from_center_size(
                        image_rect.right_bottom(),
                        Vec2::splat(14.0),
                    );
                    painter.rect_filled(handle, 2.0, Color32::from_rgb(70, 170, 255));
                    let resize = ui.interact(
                        handle,
                        ui.make_persistent_id(("resize-layer", index)),
                        Sense::drag(),
                    );
                    if resize.dragged() {
                        let base_width = (layer.source_size[0] as f32 * scale).max(1.0);
                        layer.scale = (layer.scale + resize.drag_motion().x / base_width)
                            .clamp(0.02, 8.0);
                    }
                }
            }
        }

        // Draw the grid after the image layers so it remains visible above
        // the full-screen background texture.
        if self.show_grid {
            let grid_color = Color32::from_rgba_unmultiplied(255, 255, 255, 175);
            for i in 1..4 {
                let x = scene_rect.left() + scene_rect.width() * i as f32 / 4.0;
                let y = scene_rect.top() + scene_rect.height() * i as f32 / 4.0;
                painter.line_segment(
                    [Pos2::new(x, scene_rect.top()), Pos2::new(x, scene_rect.bottom())],
                    Stroke::new(1.5_f32, grid_color),
                );
                painter.line_segment(
                    [Pos2::new(scene_rect.left(), y), Pos2::new(scene_rect.right(), y)],
                    Stroke::new(1.25_f32, grid_color),
                );
            }
            painter.rect_stroke(
                scene_rect,
                0.0,
                Stroke::new(1.5_f32, Color32::from_white_alpha(150)),
                egui::StrokeKind::Inside,
            );
        }

        if self.layers.is_empty() {
            painter.text(
                scene_rect.center(),
                egui::Align2::CENTER_CENTER,
                "将 PNG / JPG 图片拖到这里",
                egui::FontId::proportional(22.0),
                Color32::LIGHT_GRAY,
            );
        }
    }
}

impl eframe::App for WallpaperEditor {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let dropped = ctx.input(|input| input.raw.dropped_files.clone());
        for file in dropped {
            if let Some(path) = file.path {
                self.add_image(path);
            }
        }

        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("动态壁纸编辑器");
                ui.separator();
                if ui.button("导入图片").clicked() {
                    self.import_dialog();
                }
                if ui.button("保存项目").clicked() {
                    if let Err(error) = self.save() {
                        self.status = error;
                    }
                }
                let grid_label = if self.show_grid { "网格：已开启" } else { "网格：已关闭" };
                if ui.selectable_label(self.show_grid, grid_label).clicked() {
                    self.show_grid = !self.show_grid;
                    self.status = if self.show_grid {
                        "已开启画布辅助网格。".to_string()
                    } else {
                        "已关闭画布辅助网格。".to_string()
                    };
                }
                if ui.button("应用到桌面").clicked() {
                    self.apply_to_desktop(ctx);
                }
            });
        });

        egui::SidePanel::left("layers")
            .default_width(220.0)
            .show(ctx, |ui| {
                ui.heading("图层");
                ui.separator();

                let mut remove = None;
                for index in 0..self.layers.len() {
                    // Give every row and every checkbox an explicit stable ID.
                    // This prevents egui's auto-ID generation from ever
                    // associating two identically labelled "显示" controls.
                    ui.push_id(("layer-row", index), |ui| {
                        ui.horizontal(|ui| {
                            let name = self.layers[index]
                                .source
                                .file_name()
                                .and_then(|value| value.to_str())
                                .unwrap_or("图片图层")
                                .to_string();
                            let visible = &mut self.layers[index].visible;
                            let changed = ui.push_id("visibility-toggle", |ui| {
                                ui.checkbox(visible, "显示")
                            }).inner.changed();
                            if changed {
                                self.status = format!(
                                    "图层「{}」现在{}。",
                                    name,
                                    if self.layers[index].visible { "显示" } else { "隐藏" }
                                );
                            }

                            let selected = self.selected == Some(index);
                            if ui.selectable_label(selected, format!("{}：{}", index + 1, name)).clicked() {
                                self.selected = Some(index);
                            }
                            if ui.small_button("↑").clicked() && index > 0 {
                                self.layers.swap(index, index - 1);
                                self.selected = Some(index - 1);
                            }
                            if ui.small_button("↓").clicked() && index + 1 < self.layers.len() {
                                self.layers.swap(index, index + 1);
                                self.selected = Some(index + 1);
                            }
                            if ui.small_button("×").clicked() {
                                remove = Some(index);
                            }
                        });
                    });
                }
                if let Some(index) = remove {
                    self.layers.remove(index);
                    self.selected = if self.layers.is_empty() {
                        None
                    } else {
                        Some(index.min(self.layers.len() - 1))
                    };
                }

                ui.add_space(8.0);
                if ui.button("+ 添加图层").clicked() {
                    self.import_dialog();
                }
                ui.separator();
                ui.label("列表越靠下，图层越靠前。");
                ui.label("每行“显示”复选框独立控制对应图层。");
            });

        egui::SidePanel::right("properties")
            .default_width(230.0)
            .show(ctx, |ui| {
                ui.heading("图层属性");
                ui.separator();

                if let Some(index) = self.selected.filter(|index| *index < self.layers.len()) {
                    let layer = &mut self.layers[index];
                    ui.label(
                        layer
                            .source
                            .file_name()
                            .and_then(|value| value.to_str())
                            .unwrap_or("图片图层"),
                    );
                    let visibility_changed = ui
                        .push_id(("selected-layer-visibility", index), |ui| {
                            ui.checkbox(&mut layer.visible, "显示此图层")
                        })
                        .inner
                        .changed();
                    if visibility_changed {
                        self.status = format!(
                            "图层「{}」现在{}。",
                            layer.source.file_name().and_then(|value| value.to_str()).unwrap_or("图片图层"),
                            if layer.visible { "显示" } else { "隐藏" }
                        );
                    }
                    ui.label("位置坐标（可拖动滑块，也可输入数值）");
                    ui.add(egui::Slider::new(&mut layer.x, -1920..=3840).text("位置 X"));
                    ui.add(egui::DragValue::new(&mut layer.x).speed(1).prefix("X："));
                    ui.add(egui::Slider::new(&mut layer.y, -1080..=2160).text("位置 Y"));
                    ui.add(egui::DragValue::new(&mut layer.y).speed(1).prefix("Y："));
                    ui.add(
                        egui::Slider::new(&mut layer.scale, 0.02..=8.0)
                            .text("大小")
                            .fixed_decimals(2),
                    );
                    ui.add(egui::Slider::new(&mut layer.opacity, 0..=255).text("透明度"));
                    ui.separator();
                    ui.label(format!(
                        "原图尺寸：{} × {}",
                        layer.source_size[0], layer.source_size[1]
                    ));
                    if ui.button("居中").clicked() {
                        let factor = (DESIGN_WIDTH / layer.source_size[0] as f32)
                            .min(DESIGN_HEIGHT / layer.source_size[1] as f32)
                            .min(1.0)
                            * layer.scale;
                        layer.x = ((DESIGN_WIDTH - layer.source_size[0] as f32 * factor) * 0.5)
                            .round() as i64;
                        layer.y = ((DESIGN_HEIGHT - layer.source_size[1] as f32 * factor) * 0.5)
                            .round() as i64;
                    }
                } else {
                    ui.label("选择一个图层以编辑属性。");
                }
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.heading("实时预览");
                ui.label("拖动图层移动；拖动选中图层右下角的蓝色方块调整大小。");
            });
            ui.add_space(8.0);
            self.draw_canvas(ui, ctx);
        });

        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(&self.status);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(format!("图层：{}", self.layers.len()));
                    ui.separator();
                    ui.label("画布参考：1920 × 1080");
                });
            });
        });
    }
}

pub fn run() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1360.0, 860.0])
            .with_min_inner_size([960.0, 640.0]),
        ..Default::default()
    };

    eframe::run_native(
        "RustWallpaper - 动态壁纸编辑器",
        options,
        Box::new(|cc| Ok(Box::new(WallpaperEditor::new(cc)))),
    )
}
