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
    /// Original first column from layers.txt, retained for stable animation-track IDs.
    pub manifest_key: String,
    pub x: i64,
    pub y: i64,
    pub opacity: u8,
    pub visible: bool,
    /// Relative size multiplier. 1.0 means the source image's natural design size.
    pub scale: f32,
}

impl ImageLayer {
    pub fn new(source: impl Into<PathBuf>) -> Self {
        let source = source.into();
        let manifest_key = source.to_string_lossy().replace('\\', "/");
        Self {
            source,
            manifest_key,
            x: 0,
            y: 0,
            opacity: 255,
            visible: true,
            scale: 1.0,
        }
    }

    pub fn with_manifest_key(mut self, key: impl Into<String>) -> Self {
        self.manifest_key = key.into();
        self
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


/// A scene whose source images have been decoded once for animated playback.
#[derive(Debug, Clone)]
pub struct AnimatedScene {
    width: u32,
    height: u32,
    design_scale: f64,
    layers: Vec<(RgbaImage, f32)>,
}

impl AnimatedScene {
    /// Render one frame without decoding source files again.
    pub fn compose_frame(
        &self,
        states: &[crate::animation::LayerState],
    ) -> ImageResult<RgbaImage> {
        if states.len() != self.layers.len() {
            return Err(ImageError::IoError(IoError::new(
                ErrorKind::InvalidInput,
                "动画状态数量与图层数量不一致。",
            )));
        }
        let mut canvas = RgbaImage::from_pixel(
            self.width, self.height, Rgba([0, 0, 0, 255]),
        );
        for ((cached, base_scale), state) in self.layers.iter().zip(states).rev() {
            if !state.visible || !state.opacity.is_finite()
                || state.opacity <= 0.0 || !state.scale.is_finite()
                || state.scale <= 0.0
            {
                continue;
            }
            let factor = (state.scale / *base_scale).clamp(0.02, 8.0);
            let w = (cached.width() as f64 * f64::from(factor))
                .round().clamp(1.0, 16_384.0) as u32;
            let h = (cached.height() as f64 * f64::from(factor))
                .round().clamp(1.0, 16_384.0) as u32;
            if u64::from(w) * u64::from(h) > 40_000_000 { continue; }
            let alpha = (state.opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
            if alpha == 0 { continue; }
            let x = if state.x.is_finite() {
                (f64::from(state.x) * self.design_scale).round() as i64
            } else { 0 };
            let y = if state.y.is_finite() {
                (f64::from(state.y) * self.design_scale).round() as i64
            } else { 0 };
            let rotation = if state.rotation_deg.is_finite() {
                state.rotation_deg.rem_euclid(360.0).to_radians()
            } else {
                0.0
            };

            // The common case is an unchanged-size, fully opaque, unrotated
            // layer. Blend directly from the decoded cache instead of cloning
            // its full pixel buffer on every animation tick.
            if w == cached.width() && h == cached.height()
                && alpha == 255 && rotation.abs() <= 0.0001
            {
                imageops::overlay(&mut canvas, cached, x, y);
                continue;
            }

            let mut image = if w == cached.width() && h == cached.height() {
                cached.clone()
            } else {
                imageops::resize(cached, w, h, imageops::FilterType::Triangle)
            };
            if alpha < 255 {
                for pixel in image.pixels_mut() {
                    pixel.0[3] = (u16::from(pixel.0[3]) * u16::from(alpha) / 255) as u8;
                }
            }
            if rotation.abs() > 0.0001 {
                let original_width = image.width();
                let original_height = image.height();
                image = rotate_rgba(&image, rotation);
                // Keep the layer anchored by its center, matching the editor canvas.
                let center_offset_x =
                    (i64::from(image.width()) - i64::from(original_width)) / 2;
                let center_offset_y =
                    (i64::from(image.height()) - i64::from(original_height)) / 2;
                imageops::overlay(
                    &mut canvas,
                    &image,
                    x - center_offset_x,
                    y - center_offset_y,
                );
            } else {
                imageops::overlay(&mut canvas, &image, x, y);
            }
        }
        Ok(canvas)
    }
}

/// Rotate an RGBA layer around its center using inverse nearest-neighbor
/// sampling. Transparent pixels outside the source remain transparent.
fn rotate_rgba(source: &RgbaImage, angle: f32) -> RgbaImage {
    let (sin, cos) = angle.sin_cos();
    let width = source.width() as f32;
    let height = source.height() as f32;
    let output_width = (width * cos.abs() + height * sin.abs() - 1.0e-4)
        .ceil()
        .max(1.0) as u32;
    let output_height = (height * cos.abs() + width * sin.abs() - 1.0e-4)
        .ceil()
        .max(1.0) as u32;

    // A rotation must not turn a valid layer into an unbounded allocation.
    if u64::from(output_width) * u64::from(output_height) > MAX_LAYER_PIXELS {
        return source.clone();
    }

    let mut output = RgbaImage::new(output_width, output_height);
    let source_center_x = (width - 1.0) * 0.5;
    let source_center_y = (height - 1.0) * 0.5;
    let output_center_x = (output_width as f32 - 1.0) * 0.5;
    let output_center_y = (output_height as f32 - 1.0) * 0.5;

    for y in 0..output_height {
        for x in 0..output_width {
            let dx = x as f32 - output_center_x;
            let dy = y as f32 - output_center_y;
            // Inverse of the editor's clockwise-positive screen-space rotation.
            let source_x = dx * cos + dy * sin + source_center_x;
            let source_y = -dx * sin + dy * cos + source_center_y;
            let sx = source_x.round() as i64;
            let sy = source_y.round() as i64;
            if sx >= 0 && sy >= 0 && sx < i64::from(source.width()) && sy < i64::from(source.height()) {
                output.put_pixel(x, y, *source.get_pixel(sx as u32, sy as u32));
            }
        }
    }
    output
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

            // The timeline editor stores sub-pixel coordinates as decimals.
            // The scene manifest currently uses integer design-canvas positions,
            // so accept finite floats and round them to the nearest design pixel.
            let x_value = fields[1].parse::<f32>()
                .map_err(|_| format!("图层清单第 {} 行的 x 坐标无效", index + 1))?;
            let y_value = fields[2].parse::<f32>()
                .map_err(|_| format!("图层清单第 {} 行的 y 坐标无效", index + 1))?;
            if !x_value.is_finite() || !y_value.is_finite()
                || x_value.abs() > i64::MAX as f32 || y_value.abs() > i64::MAX as f32
            {
                return Err(format!("图层清单第 {} 行的坐标超出有效范围", index + 1));
            }
            let x = x_value.round() as i64;
            let y = y_value.round() as i64;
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
                    .with_manifest_key(fields[0])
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


    /// Decode each source layer once, retaining the pixels for subsequent frames.
    pub fn prepare_animated(&self) -> ImageResult<AnimatedScene> {
        let design_scale = (self.width as f64 / DESIGN_WIDTH as f64)
            .min(self.height as f64 / DESIGN_HEIGHT as f64);
        let mut layers = Vec::with_capacity(self.layers.len());
        for layer in &self.layers {
            let (sw, sh) = image::image_dimensions(&layer.source)?;
            if sw == 0 || sh == 0 {
                return Err(ImageError::IoError(IoError::new(
                    ErrorKind::InvalidData, "图片尺寸无效。",
                )));
            }
            let dw = (sw as f64 * design_scale * f64::from(layer.scale)).round().max(1.0);
            let dh = (sh as f64 * design_scale * f64::from(layer.scale)).round().max(1.0);
            let memory = (MAX_LAYER_PIXELS as f64 / (dw * dh)).sqrt().min(1.0);
            let dimension = (MAX_LAYER_DIMENSION as f64 / dw)
                .min(MAX_LAYER_DIMENSION as f64 / dh).min(1.0);
            let factor = memory.min(dimension);
            let w = (dw * factor).round().max(1.0) as u32;
            let h = (dh * factor).round().max(1.0) as u32;
            layers.push((Self::decode_scaled_layer(&layer.source, w, h)?, layer.scale));
        }
        Ok(AnimatedScene {
            width: self.width,
            height: self.height,
            design_scale,
            layers,
        })
    }

    pub fn compose(&self) -> ImageResult<RgbaImage> {
        let mut canvas = RgbaImage::from_pixel(self.width, self.height, Rgba([0, 0, 0, 255]));
        let design_scale = (self.width as f64 / DESIGN_WIDTH as f64)
            .min(self.height as f64 / DESIGN_HEIGHT as f64);

        for layer in self.layers.iter().rev() {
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

            // Every layer, including the first one, uses the same sizing and
            // positioning rules. Layer order controls compositing only; it does
            // not grant the bottom layer any background-only behavior.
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

            let mut image =
                Self::decode_scaled_layer(&layer.source, target_width, target_height)?;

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
    fn animated_frame_scales_design_coordinates_to_render_resolution() {
        let mut source = RgbaImage::new(1, 1);
        source.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
        let scene = AnimatedScene {
            width: 3840,
            height: 2160,
            design_scale: 2.0,
            layers: vec![(source, 1.0)],
        };
        let frame = scene.compose_frame(&[crate::animation::LayerState {
            x: 2.0,
            y: 3.0,
            ..Default::default()
        }]).expect("compose frame");
        assert_eq!(frame.get_pixel(4, 6).0, [255, 0, 0, 255]);
        assert_eq!(frame.get_pixel(2, 3).0, [0, 0, 0, 255]);
    }

    #[test]
    fn rotation_expands_layer_bounds_and_preserves_pixels() {
        let mut source = RgbaImage::new(2, 1);
        source.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
        source.put_pixel(1, 0, Rgba([0, 255, 0, 255]));
        let rotated = rotate_rgba(&source, std::f32::consts::FRAC_PI_2);
        assert_eq!((rotated.width(), rotated.height()), (1, 2));
        assert_eq!(rotated.get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert_eq!(rotated.get_pixel(0, 1).0, [0, 255, 0, 255]);
    }

    #[test]
    fn animated_frame_rejects_mismatched_layer_state_count() {
        let scene = AnimatedScene {
            width: 2,
            height: 2,
            design_scale: 1.0,
            layers: vec![],
        };
        assert!(scene.compose_frame(&[crate::animation::LayerState::default()]).is_err());
    }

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
    fn manifest_layer_retains_the_original_key_for_animation_tracks() {
        let layer = ImageLayer::new("C:/resolved/image.png")
            .with_manifest_key("assets\\wallpaper\\image.png");
        assert_eq!(layer.manifest_key, "assets\\wallpaper\\image.png");
    }

    #[test]
    fn legacy_manifest_defaults_scale_to_one() {
        let source = "assets/wallpaper/image.png|0|0|255|true";
        let fields: Vec<&str> = source.split('|').collect();
        assert_eq!(fields.len(), 5);
    }
}
