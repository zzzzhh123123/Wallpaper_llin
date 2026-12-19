use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

use eframe::egui;
use rfd::FileDialog;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct WallpaperManifest {
    id: String,
    name: String,
    created_unix: u64,
    preview: String,
}

#[derive(Clone)]
struct WallpaperEntry {
    root: PathBuf,
    manifest: WallpaperManifest,
}

pub struct WallpaperLibrary {
    library_root: PathBuf,
    entries: Vec<WallpaperEntry>,
    selected: Option<usize>,
    preview: Option<egui::TextureHandle>,
    status: String,
    rename: String,
}

fn default_library_root() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
        .join("RustWallpaper")
        .join("wallpapers")
}

fn safe_id() -> String {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)
        .unwrap_or_default().as_nanos();
    format!("wallpaper_{stamp:x}")
}

impl WallpaperLibrary {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let root = default_library_root();
        let mut app = Self {
            library_root: root,
            entries: Vec::new(),
            selected: None,
            preview: None,
            status: "导入图片即可创建第一套壁纸。原始图片不会被移动或删除。".into(),
            rename: String::new(),
        };
        app.reload();
        let mut style = (*cc.egui_ctx.style()).clone();
        style.visuals = egui::Visuals::dark();
        cc.egui_ctx.set_style(style);
        app
    }

    fn reload(&mut self) {
        self.entries.clear();
        let Ok(items) = fs::read_dir(&self.library_root) else { return };
        for item in items.flatten() {
            let root = item.path();
            let path = root.join("manifest.json");
            let Ok(bytes) = fs::read(path) else { continue };
            let Ok(manifest) = serde_json::from_slice::<WallpaperManifest>(&bytes) else { continue };
            if root.join("config").join("layers.txt").is_file() {
                self.entries.push(WallpaperEntry { root, manifest });
            }
        }
        self.entries.sort_by(|a, b| a.manifest.name.cmp(&b.manifest.name));
        if self.entries.is_empty() {
            self.selected = None;
            self.preview = None;
            self.rename.clear();
        } else {
            self.selected = Some(self.selected.unwrap_or(0).min(self.entries.len() - 1));
            self.update_selected_name();
        }
    }

    fn update_selected_name(&mut self) {
        self.rename = self.selected.and_then(|i| self.entries.get(i))
            .map(|e| e.manifest.name.clone()).unwrap_or_default();
    }

    fn select(&mut self, index: usize, ctx: &egui::Context) {
        self.selected = Some(index);
        self.update_selected_name();
        self.preview = None;
        let Some(entry) = self.entries.get(index) else { return };
        let preview_path = entry.root.join(&entry.manifest.preview);
        if let Ok((w, h, pixels)) = crate::image_decode::load_preview_rgba(&preview_path, 960, 540) {
            let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &pixels);
            self.preview = Some(ctx.load_texture(
                format!("preview-{}", entry.manifest.id), image, egui::TextureOptions::LINEAR
            ));
        }
    }

    fn import_images(&mut self, ctx: &egui::Context) {
        let Some(files) = FileDialog::new()
            .add_filter("图片", &["png", "jpg", "jpeg", "bmp"])
            .set_title("选择壁纸图片（可多选图层）")
            .pick_files() else { return };
        if files.is_empty() { return; }
        let id = safe_id();
        let root = self.library_root.join(&id);
        let assets = root.join("assets");
        let config = root.join("config");
        if let Err(error) = fs::create_dir_all(&assets).and_then(|_| fs::create_dir_all(&config)) {
            self.status = format!("创建壁纸目录失败：{error}");
            return;
        }

        let mut lines = vec!["# path|x|y|opacity(0-255)|visible|scale".to_string()];
        let mut copied = Vec::new();
        for (index, source) in files.iter().enumerate() {
            let Some(ext) = source.extension().and_then(|s| s.to_str()) else { continue };
            let name = source.file_name().and_then(|s| s.to_str()).unwrap_or("layer");
            let target_name = format!("layer_{index:03}.{}", ext.to_ascii_lowercase());
            let target = assets.join(&target_name);
            match fs::copy(source, &target) {
                Ok(_) => {
                    lines.push(format!("assets/{target_name}|0|0|255|true|1.0"));
                    copied.push(target_name);
                    if index == 0 {
                        let _ = fs::copy(&target, root.join("preview.jpg"));
                    }
                    let _ = name;
                }
                Err(error) => {
                    self.status = format!("复制素材失败（{}）：{error}", source.display());
                    let _ = fs::remove_dir_all(&root);
                    return;
                }
            }
        }
        if copied.is_empty() {
            let _ = fs::remove_dir_all(&root);
            self.status = "没有导入有效图片。".into();
            return;
        }
        if let Err(error) = fs::write(config.join("layers.txt"), lines.join("\n")) {
            self.status = format!("写入图层配置失败：{error}");
            return;
        }
        let document = crate::animation::AnimationDocument::default();
        let json = document.to_json().unwrap_or_else(|_| "{}".into());
        if let Err(error) = fs::write(config.join("animation.json"), json) {
            self.status = format!("写入动画配置失败：{error}");
            return;
        }
        let name = files[0].file_stem().and_then(|s| s.to_str()).unwrap_or("新建壁纸").to_string();
        let manifest = WallpaperManifest {
            id: id.clone(),
            name,
            created_unix: SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs(),
            preview: copied.first().map(|n| format!("assets/{n}")).unwrap_or_default(),
        };
        let bytes = serde_json::to_vec_pretty(&manifest).unwrap_or_default();
        if let Err(error) = fs::write(root.join("manifest.json"), bytes) {
            self.status = format!("保存壁纸信息失败：{error}");
            return;
        }
        self.reload();
        if let Some(index) = self.entries.iter().position(|entry| entry.manifest.id == id) {
            self.select(index, ctx);
        }
        self.status = format!("已导入 {} 个图层；原始文件保持不变。", copied.len());
    }

    fn selected_entry(&self) -> Option<&WallpaperEntry> {
        self.selected.and_then(|i| self.entries.get(i))
    }

    fn launch_selected(&mut self, mode: &str) {
        let Some(entry) = self.selected_entry() else {
            self.status = "请先选择一套壁纸。".into();
            return;
        };
        let executable = match std::env::current_exe() {
            Ok(path) => path,
            Err(error) => { self.status = format!("无法定位程序：{error}"); return; }
        };
        match Command::new(executable).arg(mode).arg(&entry.root).spawn() {
            Ok(_) => self.status = if mode == "--play" {
                format!("已启动桌面播放器：{}", entry.manifest.name)
            } else {
                format!("已打开编辑器：{}", entry.manifest.name)
            },
            Err(error) => self.status = format!("启动失败：{error}"),
        }
    }

    fn save_name(&mut self) {
        let Some(index) = self.selected else { return };
        let Some(entry) = self.entries.get(index) else { return };
        let mut manifest = entry.manifest.clone();
        let name = self.rename.trim();
        if name.is_empty() {
            self.status = "壁纸名称不能为空。".into();
            return;
        }
        manifest.name = name.to_string();
        match serde_json::to_vec_pretty(&manifest)
            .map_err(|e| e.to_string())
            .and_then(|bytes| fs::write(entry.root.join("manifest.json"), bytes).map_err(|e| e.to_string())) {
            Ok(()) => { self.reload(); self.status = "壁纸名称已保存。".into(); }
            Err(error) => self.status = format!("保存名称失败：{error}"),
        }
    }

    fn delete_selected(&mut self) {
        let Some(entry) = self.selected_entry().cloned() else { return };
        match fs::remove_dir_all(&entry.root) {
            Ok(()) => { self.reload(); self.status = "已从壁纸库删除该项目文件夹。".into(); }
            Err(error) => self.status = format!("删除失败：{error}"),
        }
    }
}

impl eframe::App for WallpaperLibrary {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        egui::TopBottomPanel::top("library-toolbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("RustWallpaper");
                ui.separator();
                if ui.button("导入壁纸").clicked() { self.import_images(ctx); }
                if ui.button("刷新").clicked() { self.reload(); }
                ui.label(format!("壁纸数量：{}", self.entries.len()));
            });
        });

        egui::SidePanel::left("wallpaper-list").default_width(260.0).show(ctx, |ui| {
            ui.heading("我的壁纸");
            ui.separator();
            egui::ScrollArea::vertical().show(ui, |ui| {
                for index in 0..self.entries.len() {
                    let entry = &self.entries[index];
                    let selected = self.selected == Some(index);
                    if ui.selectable_label(selected, format!("🖼  {}", entry.manifest.name)).clicked() {
                        self.select(index, ctx);
                    }
                }
            });
        });

        egui::SidePanel::right("wallpaper-actions").default_width(250.0).show(ctx, |ui| {
            ui.heading("壁纸管理");
            ui.separator();
            if self.selected_entry().is_some() {
                ui.label("名称");
                ui.text_edit_singleline(&mut self.rename);
                if ui.button("保存名称").clicked() { self.save_name(); }
                ui.add_space(12.0);
                if ui.button("应用到桌面").clicked() { self.launch_selected("--play"); }
                if ui.button("编辑动画").clicked() { self.launch_selected("--timeline"); }
                if ui.button("编辑图层").clicked() { self.launch_selected("--editor"); }
                ui.separator();
                ui.label("项目设置");
                ui.weak("帧率、画质和显示模式将在后续设置阶段开放。");
                if ui.button("删除此壁纸").clicked() {
                    self.status = "再次点击“确认删除”以删除此壁纸项目。".into();
                }
                if self.status.contains("再次点击") && ui.button("确认删除").clicked() {
                    self.delete_selected();
                }
            } else {
                ui.label("选择或导入一套壁纸以查看操作。");
            }
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("静态预览");
            ui.separator();
            if let Some(texture) = &self.preview {
                let available = ui.available_size();
                let size = texture.size_vec2();
                let scale = (available.x / size.x).min(available.y / size.y).min(1.0);
                ui.centered_and_justified(|ui| {
                    ui.image((texture.id(), size * scale));
                });
            } else {
                ui.centered_and_justified(|ui| {
                    ui.label("暂无预览。导入 PNG / JPG 图片开始创建壁纸。");
                });
            }
        });

        egui::TopBottomPanel::bottom("library-status").show(ctx, |ui| {
            ui.label(&self.status);
        });
    }
}

pub fn run() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1320.0, 820.0])
            .with_min_inner_size([980.0, 640.0]),
        ..Default::default()
    };
    eframe::run_native(
        "RustWallpaper - 壁纸管理",
        options,
        Box::new(|cc| Ok(Box::new(WallpaperLibrary::new(cc)))),
    )
}
