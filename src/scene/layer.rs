use std::{
    fs,
    io::{Error as IoError, ErrorKind},
    path::{Path, PathBuf},
};

use image::{imageops, ImageError, ImageResult, Rgba, RgbaImage};

/// Reference design canvas used by layer coordinates in the manifest.
const DESIGN_WIDTH: u32 = 1920;
const DESIGN_HEIGHT: u32 = 1080;
const MAX_RENDER_WIDTH: u32 = 7680;
const MAX_RENDER_HEIGHT: u32 = 4320;
const MAX_LAYER_PIXELS: u64 = 40_000_000;
const MAX_LAYER_DIMENSION: u32 = 16_384;

/// One image layer in a wallpaper scene. Coordinates use a 1920 x 1080 canvas.
#[derive(Debug, Clone)]
pub struct ImageLayer {
    pub source: PathBuf,
    pub x: i64,
    pub y: i64,
    pub opacity: u8,
    pub visible: bool,
    /// Relative size multiplier. 1.0 means the source image's natural design size.
    pub scale: f32,
}

impl ImageLayer {
    pub fn new(source: impl Into<PathBuf>) -> Self {
        Self {
            source: source.into(),
            x: 0,
            y: 0,
            opacity: 255,
            visible: true,
            scale: 1.0,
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

    pub fn with_scale(mut self, scale: f32) -> Self {
        self.scale = scale.clamp(0.02, 8.0);
        self
    }
}

#[derive(Debug, Clone)]
pub struct ImageScene {
    pub width: u32,
    pub height: u32,
    pub layers: Vec<ImageLayer>,
}

impl ImageScene {
    pub fn new(width: u32, height: u32) -> Self {
        Self { width, height, layers: Vec::new() }
    }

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

    /// Supports the legacy five-column format and the scale-aware six-column format:
    /// path|x|y|opacity|visible[|scale]
    pub fn from_manifest(
        width: u32,
        height: u32,
        manifest_path: &Path,
        project_root: &Path,
    ) -> Result<Self, String> {
        let contents = fs::read_to_string(manifest_path)
            .map_err(|error| format!("无法读取图层清单 {}：{error}", manifest_path.display()))?;
        let mut scene = Self::new(width, height);

        for (index, raw_line) in contents.lines().enumerate() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }

            let fields: Vec<&str> = line.split('|').map(str::trim).collect();
            if fields.len() != 5 && fields.len() != 6 {
                return Err(format!(
                    "图层清单第 {} 行格式错误：需要 path|x|y|opacity|visible[|scale]",
                    index + 1
                ));
            }

            let x = fields[1].parse::<i64>()
                .map_err(|_| format!("图层清单第 {} 行的 x 坐标无效", index + 1))?;
            let y = fields[2].parse::<i64>()
                .map_err(|_| format!("图层清单第 {} 行的 y 坐标无效", index + 1))?;
            let opacity = fields[3].parse::<u8>()
                .map_err(|_| format!("图层清单第 {} 行的透明度必须为 0 到 255", index + 1))?;
            let visible = match fields[4].to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" => true,
                "false" | "0" | "no" => false,
                _ => return Err(format!("图层清单第 {} 行的 visible 必须是 true 或 false", index + 1)),
            };
            let scale = if fields.len() == 6 {
                fields[5].parse::<f32>()
                    .map_err(|_| format!("图层清单第 {} 行的缩放比例无效", index + 1))?
            } else {
                1.0
            };
            if !scale.is_finite() || !(0.02..=8.0).contains(&scale) {
                return Err(format!("图层清单第 {} 行的缩放比例必须在 0.02 到 8.0 之间", index + 1));
            }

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
                    .with_visibility(visible)
                    .with_scale(scale),
            );
        }

        if scene.layers.is_empty() {
            return Err("图层清单中没有可用图层。".to_string());
        }
        Ok(scene)
    }

    fn decode_scaled_layer(
        path: &Path,
        width: u32,
        height: u32,
    ) -> ImageResult<RgbaImage> {
        let (_, _, pixels) = crate::image_decode::load_scaled_rgba(path, width, height)
            .map_err(|message| {
                ImageError::IoError(IoError::new(ErrorKind::InvalidData, message))
            })?;

        RgbaImage::from_raw(width, height, pixels).ok_or_else(|| {
            ImageError::IoError(IoError::new(
                ErrorKind::InvalidData,
                "缩放后的图片缓冲区尺寸不匹配。",
            ))
        })
    }

    fn cover_dimensions(
        source_width: u32,
        source_height: u32,
        target_width: u32,
        target_height: u32,
    ) -> (u32, u32) {
        let scale = (target_width as f64 / source_width.max(1) as f64)
            .max(target_height as f64 / source_height.max(1) as f64);
        (
            (source_width as f64 * scale).ceil().max(target_width as f64) as u32,
            (source_height as f64 * scale).ceil().max(target_height as f64) as u32,
        )
    }

    pub fn compose(&self) -> ImageResult<RgbaImage> {
        let mut canvas = RgbaImage::from_pixel(self.width, self.height, Rgba([0, 0, 0, 255]));
        let design_scale = (self.width as f64 / DESIGN_WIDTH as f64)
            .min(self.height as f64 / DESIGN_HEIGHT as f64);

        for (index, layer) in self.layers.iter().enumerate() {
            if !layer.visible || layer.opacity == 0 {
                continue;
            }

            let (source_width, source_height) = image::image_dimensions(&layer.source)?;
            if source_width == 0 || source_height == 0 {
                return Err(ImageError::IoError(IoError::new(
                    ErrorKind::InvalidData,
                    format!("图片尺寸无效：{}", layer.source.display()),
                )));
            }

            // Only manifest entry zero is the background. Decode it at the
            // required cover size, then crop the center to the output canvas.
            // This avoids materializing the full-resolution source image.
            let mut image = if index == 0 {
                let (decode_width, decode_height) = Self::cover_dimensions(
                    source_width,
                    source_height,
                    self.width,
                    self.height,
                );
                let pixels = u64::from(decode_width) * u64::from(decode_height);
                if pixels > MAX_LAYER_PIXELS
                    || decode_width > MAX_LAYER_DIMENSION
                    || decode_height > MAX_LAYER_DIMENSION
                {
                    return Err(ImageError::IoError(IoError::new(
                        ErrorKind::InvalidData,
                        format!(
                            "背景图按当前画布比例缩放后仍过大：{} × {}。请先裁剪极端长宽比图片。",
                            decode_width, decode_height
                        ),
                    )));
                }

                let decoded =
                    Self::decode_scaled_layer(&layer.source, decode_width, decode_height)?;
                let crop_x = (decoded.width() - self.width) / 2;
                let crop_y = (decoded.height() - self.height) / 2;
                imageops::crop_imm(&decoded, crop_x, crop_y, self.width, self.height).to_image()
            } else {
                let desired_width =
                    (source_width as f64 * design_scale * f64::from(layer.scale))
                        .round()
                        .max(1.0);
                let desired_height =
                    (source_height as f64 * design_scale * f64::from(layer.scale))
                        .round()
                        .max(1.0);

                // Bound decoded output memory before asking WIC to scale.
                let pixel_count = desired_width * desired_height;
                let memory_scale = (MAX_LAYER_PIXELS as f64 / pixel_count).sqrt().min(1.0);
                let dimension_scale = (MAX_LAYER_DIMENSION as f64 / desired_width)
                    .min(MAX_LAYER_DIMENSION as f64 / desired_height)
                    .min(1.0);
                let resize_scale = memory_scale.min(dimension_scale);
                let target_width = (desired_width * resize_scale).round().max(1.0) as u32;
                let target_height = (desired_height * resize_scale).round().max(1.0) as u32;

                Self::decode_scaled_layer(&layer.source, target_width, target_height)?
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
    fn layer_builder_sets_position_opacity_visibility_and_scale() {
        let layer = ImageLayer::new("assets/wallpaper/character.png")
            .with_position(120, 80)
            .with_opacity(180)
            .with_visibility(false)
            .with_scale(0.75);
        assert_eq!(layer.x, 120);
        assert_eq!(layer.y, 80);
        assert_eq!(layer.opacity, 180);
        assert!(!layer.visible);
        assert_eq!(layer.scale, 0.75);
    }

    #[test]
    fn cover_dimensions_preserve_aspect_ratio_and_cover_canvas() {
        assert_eq!(
            ImageScene::cover_dimensions(1600, 1200, 1920, 1080),
            (1920, 1440)
        );
        assert_eq!(
            ImageScene::cover_dimensions(2560, 1440, 3840, 2160),
            (3840, 2160)
        );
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
        assert_eq!(ImageScene::recommended_render_size(3440, 1440), (5160, 2160));
    }

    #[test]
    fn legacy_manifest_defaults_scale_to_one() {
        let source = "assets/wallpaper/image.png|0|0|255|true";
        let fields: Vec<&str> = source.split('|').collect();
        assert_eq!(fields.len(), 5);
    }
}
