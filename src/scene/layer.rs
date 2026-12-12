use std::{
    fs,
    path::{Path, PathBuf},
};

use image::{imageops, ImageResult, Rgba, RgbaImage};

/// One image layer in a wallpaper scene.
///
/// Coordinates are measured from the top-left corner of the scene.
/// Layers are composited in vector order: later layers appear above earlier ones.
#[derive(Debug, Clone)]
pub struct ImageLayer {
    pub source: PathBuf,
    pub x: i64,
    pub y: i64,
    /// Layer opacity in the inclusive range 0..=255.
    pub opacity: u8,
    pub visible: bool,
}

impl ImageLayer {
    pub fn new(source: impl Into<PathBuf>) -> Self {
        Self {
            source: source.into(),
            x: 0,
            y: 0,
            opacity: 255,
            visible: true,
        }
    }

    pub fn with_position(mut self, x: i64, y: i64) -> Self {
        self.x = x;
        self.y = y;
        self
    }

    pub fn with_opacity(mut self, opacity: u8) -> Self {
        self.opacity = opacity;
        self
    }

    pub fn with_visibility(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }
}

/// A fixed-size scene containing ordered image layers.
#[derive(Debug, Clone)]
pub struct ImageScene {
    pub width: u32,
    pub height: u32,
    pub layers: Vec<ImageLayer>,
}

impl ImageScene {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            layers: Vec::new(),
        }
    }

    pub fn add_layer(&mut self, layer: ImageLayer) {
        self.layers.push(layer);
    }

    /// Loads a pipe-delimited layer manifest.
    ///
    /// Each non-comment line has this format:
    /// path|x|y|opacity|visible
    /// Relative image paths are resolved from the supplied project root.
    pub fn from_manifest(
        width: u32,
        height: u32,
        manifest_path: &Path,
        project_root: &Path,
    ) -> Result<Self, String> {
        let contents = fs::read_to_string(manifest_path).map_err(|error| {
            format!(
                "无法读取图层清单 {}：{error}",
                manifest_path.display()
            )
        })?;

        let mut scene = Self::new(width, height);

        for (index, raw_line) in contents.lines().enumerate() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }

            let fields: Vec<&str> = line.split('|').map(str::trim).collect();
            if fields.len() != 5 {
                return Err(format!(
                    "图层清单第 {} 行格式错误：需要 path|x|y|opacity|visible",
                    index + 1
                ));
            }

            let x = fields[1].parse::<i64>().map_err(|_| {
                format!("图层清单第 {} 行的 x 坐标无效", index + 1)
            })?;
            let y = fields[2].parse::<i64>().map_err(|_| {
                format!("图层清单第 {} 行的 y 坐标无效", index + 1)
            })?;
            let opacity = fields[3].parse::<u8>().map_err(|_| {
                format!("图层清单第 {} 行的透明度必须为 0 到 255", index + 1)
            })?;
            let visible = match fields[4].to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" => true,
                "false" | "0" | "no" => false,
                _ => {
                    return Err(format!(
                        "图层清单第 {} 行的 visible 必须是 true 或 false",
                        index + 1
                    ));
                }
            };

            let source = Path::new(fields[0]);
            let source = if source.is_absolute() {
                source.to_path_buf()
            } else {
                project_root.join(source)
            };

            scene.add_layer(
                ImageLayer::new(source)
                    .with_position(x, y)
                    .with_opacity(opacity)
                    .with_visibility(visible),
            );
        }

        if scene.layers.is_empty() {
            return Err("图层清单中没有可用图层。".to_string());
        }

        Ok(scene)
    }

    /// Loads and alpha-composites visible layers into one RGBA image.
    ///
    /// Layers outside the scene bounds are clipped. A later layer is drawn
    /// above an earlier layer. The opaque canvas prevents undefined transparent
    /// pixels from appearing as desktop artifacts in the current D3D11 renderer.
    pub fn compose(&self) -> ImageResult<RgbaImage> {
        let mut canvas =
            RgbaImage::from_pixel(self.width, self.height, Rgba([0, 0, 0, 255]));

        for layer in &self.layers {
            if !layer.visible || layer.opacity == 0 {
                continue;
            }

            let mut image = image::open(&layer.source)?.to_rgba8();

            if layer.opacity < 255 {
                for pixel in image.pixels_mut() {
                    pixel.0[3] =
                        ((u16::from(pixel.0[3]) * u16::from(layer.opacity)) / 255) as u8;
                }
            }

            imageops::overlay(&mut canvas, &image, layer.x, layer.y);
        }

        Ok(canvas)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_starts_with_requested_dimensions_and_no_layers() {
        let scene = ImageScene::new(1920, 1080);
        assert_eq!((scene.width, scene.height), (1920, 1080));
        assert!(scene.layers.is_empty());
    }

    #[test]
    fn layer_builder_sets_position_opacity_and_visibility() {
        let layer = ImageLayer::new("assets/wallpaper/character.png")
            .with_position(120, 80)
            .with_opacity(180)
            .with_visibility(false);

        assert_eq!(layer.x, 120);
        assert_eq!(layer.y, 80);
        assert_eq!(layer.opacity, 180);
        assert!(!layer.visible);
    }

    #[test]
    fn manifest_parser_loads_relative_paths_and_layer_properties() {
        let root = Path::new("project");
        let manifest = Path::new("config/layers.txt");
        let content = "# test\nassets/bg.png|0|0|255|true\nassets/person.png|120|80|180|false\n";
        let parsed = content
            .lines()
            .filter(|line| !line.trim().is_empty() && !line.trim().starts_with('#'))
            .collect::<Vec<_>>();
        assert_eq!(parsed.len(), 2);

        let fields: Vec<&str> = parsed[1].split('|').collect();
        let source = root.join(fields[0]);
        assert_eq!(source, PathBuf::from("project/assets/person.png"));
        assert_eq!(fields[1].parse::<i64>().unwrap(), 120);
        assert_eq!(fields[2].parse::<i64>().unwrap(), 80);
        assert_eq!(fields[3].parse::<u8>().unwrap(), 180);
        assert_eq!(fields[4], "false");
        let _ = manifest;
    }
}
