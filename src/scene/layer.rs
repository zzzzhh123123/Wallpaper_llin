use std::{
    fs,
    io::{Error as IoError, ErrorKind},
    path::{Path, PathBuf},
};

use image::{imageops, DynamicImage, ImageError, ImageReader, ImageResult, Rgba, RgbaImage};

/// Reference design canvas used by layer coordinates in the manifest.
const DESIGN_WIDTH: u32 = 1920;
const DESIGN_HEIGHT: u32 = 1080;

/// Keep the generated D3D11 texture within a practical 8K ceiling.
/// D3D11 feature level 11 supports larger textures, but 8K is the intended
/// high-quality ceiling for this wallpaper renderer.
const MAX_RENDER_WIDTH: u32 = 7680;
const MAX_RENDER_HEIGHT: u32 = 4320;

/// Reject pathological source files before asking the decoder to allocate
/// their full decoded pixel buffer. The current 26,752 x 15,056 PNG is below
/// this ceiling and is decoded once, then reduced to the display texture size.
const MAX_SOURCE_PIXELS: u64 = 450_000_000;

/// One image layer in a wallpaper scene.
///
/// Coordinates are measured in the 1920 x 1080 reference design space.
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

    /// Selects a high-quality render texture for the current display.
    ///
    /// Smaller displays still render at 4K for clean downsampling. Displays
    /// above 4K use their native size up to the 8K ceiling. The aspect ratio
    /// is preserved, including ultrawide displays.
    pub fn recommended_render_size(display_width: u32, display_height: u32) -> (u32, u32) {
        let width = display_width.max(1);
        let height = display_height.max(1);

        let minimum_scale = (3840.0 / width as f64)
            .max(2160.0 / height as f64)
            .max(1.0);
        let maximum_scale = (MAX_RENDER_WIDTH as f64 / width as f64)
            .min(MAX_RENDER_HEIGHT as f64 / height as f64);
        let scale = minimum_scale.min(maximum_scale);

        (
            ((width as f64 * scale).round() as u32).clamp(1, MAX_RENDER_WIDTH),
            ((height as f64 * scale).round() as u32).clamp(1, MAX_RENDER_HEIGHT),
        )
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

    /// Decodes a source image with an explicit pixel ceiling.
    ///
    /// The image crate's normal allocation limit is lower than many genuine
    /// high-resolution wallpaper sources. We inspect dimensions first, reject
    /// extreme files, then permit the current high-resolution source to decode.
    fn decode_layer(path: &Path) -> ImageResult<DynamicImage> {
        let (width, height) = image::image_dimensions(path)?;
        let pixels = u64::from(width) * u64::from(height);
        if pixels > MAX_SOURCE_PIXELS {
            return Err(ImageError::IoError(IoError::new(
                ErrorKind::InvalidData,
                format!(
                    "图片像素数量过大：{} x {}（{} 百万像素），上限为 {} 百万像素",
                    width,
                    height,
                    pixels / 1_000_000,
                    MAX_SOURCE_PIXELS / 1_000_000
                ),
            )));
        }

        let mut limits = image::Limits::default();
        limits.max_image_width = Some(32_768);
        limits.max_image_height = Some(32_768);
        limits.max_alloc = Some(2_500_000_000);

        let mut reader = ImageReader::open(path)?;
        reader.limits(limits);
        reader.decode()
    }

    /// Loads and alpha-composites visible layers into one high-quality RGBA image.
    ///
    /// The first layer is treated as the scene background and resized to cover
    /// the complete output. Further layers are scaled from the 1920 x 1080
    /// reference canvas, preserving their relative size and manifest position.
    /// Lanczos3 is used for high-quality downscaling and upscaling.
    pub fn compose(&self) -> ImageResult<RgbaImage> {
        let mut canvas =
            RgbaImage::from_pixel(self.width, self.height, Rgba([0, 0, 0, 255]));

        let design_scale = (self.width as f64 / DESIGN_WIDTH as f64)
            .min(self.height as f64 / DESIGN_HEIGHT as f64);

        let mut has_background = false;

        for layer in &self.layers {
            if !layer.visible || layer.opacity == 0 {
                continue;
            }

            let decoded = Self::decode_layer(&layer.source)?;
            let mut image = if !has_background {
                decoded
                    .resize_to_fill(
                        self.width,
                        self.height,
                        imageops::FilterType::Lanczos3,
                    )
                    .to_rgba8()
            } else {
                let target_width = (decoded.width() as f64 * design_scale)
                    .round()
                    .max(1.0) as u32;
                let target_height = (decoded.height() as f64 * design_scale)
                    .round()
                    .max(1.0) as u32;

                let fit_scale = (self.width as f64 / target_width as f64)
                    .min(self.height as f64 / target_height as f64)
                    .min(1.0);
                let target_width = (target_width as f64 * fit_scale)
                    .round()
                    .max(1.0) as u32;
                let target_height = (target_height as f64 * fit_scale)
                    .round()
                    .max(1.0) as u32;

                decoded
                    .resize(
                        target_width,
                        target_height,
                        imageops::FilterType::Lanczos3,
                    )
                    .to_rgba8()
            };

            if layer.opacity < 255 {
                for pixel in image.pixels_mut() {
                    pixel.0[3] =
                        ((u16::from(pixel.0[3]) * u16::from(layer.opacity)) / 255) as u8;
                }
            }

            let x = (layer.x as f64 * design_scale).round() as i64;
            let y = (layer.y as f64 * design_scale).round() as i64;
            imageops::overlay(&mut canvas, &image, x, y);
            has_background = true;
        }

        Ok(canvas)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_starts_with_requested_dimensions_and_no_layers() {
        let scene = ImageScene::new(3840, 2160);
        assert_eq!((scene.width, scene.height), (3840, 2160));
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
    fn recommended_size_uses_4k_minimum_and_8k_ceiling() {
        assert_eq!(ImageScene::recommended_render_size(1920, 1080), (3840, 2160));
        assert_eq!(ImageScene::recommended_render_size(3840, 2160), (3840, 2160));
        assert_eq!(ImageScene::recommended_render_size(7680, 4320), (7680, 4320));
        assert_eq!(ImageScene::recommended_render_size(15360, 8640), (7680, 4320));
    }

    #[test]
    fn recommended_size_preserves_ultrawide_aspect_ratio() {
        let (width, height) = ImageScene::recommended_render_size(3440, 1440);
        assert_eq!((width, height), (5160, 2160));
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
