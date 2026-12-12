use std::path::{Path, PathBuf};

use image::{imageops, ImageResult, RgbaImage};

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

    /// Loads and alpha-composites visible layers into one RGBA image.
    ///
    /// Layers outside the scene bounds are clipped. A later layer is drawn
    /// above an earlier layer. This CPU composition step is intentionally
    /// separate from D3D11 texture upload so the renderer can stay focused
    /// on GPU resource management.
    pub fn compose(&self) -> ImageResult<RgbaImage> {
        let mut canvas = RgbaImage::new(self.width, self.height);

        for layer in &self.layers {
            if !layer.visible || layer.opacity == 0 {
                continue;
            }

            let mut image = image::open(Path::new(&layer.source))?.to_rgba8();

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
}
