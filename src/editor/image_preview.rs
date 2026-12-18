//! Memory-conscious image preview decoding through Windows Imaging Component (WIC).
//!
//! WIC applies the scale before pixels are copied into our process-owned buffer.
//! This avoids allocating a full-size RGBA image just to show a small editor preview.

use std::{
    os::windows::ffi::OsStrExt,
    path::Path,
};

use windows::{
    core::{IUnknown, PCWSTR},
    Win32::{
        Foundation::{GENERIC_READ, RPC_E_CHANGED_MODE},
        Graphics::Imaging::{
            CLSID_WICImagingFactory, GUID_WICPixelFormat32bppRGBA,
            IWICImagingFactory, IWICPalette, WICBitmapDitherTypeNone,
            WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
            WICDecodeMetadataCacheOnDemand,
        },
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance,
            CoInitializeEx, CoUninitialize,
        },
    },
};

struct ComApartment {
    should_uninitialize: bool,
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.should_uninitialize {
            unsafe { CoUninitialize() };
        }
    }
}

/// Calculate a bounded preview size while preserving the source aspect ratio.
fn preview_dimensions(
    source_width: u32,
    source_height: u32,
    max_width: u32,
    max_height: u32,
) -> Result<(u32, u32), String> {
    if source_width == 0 || source_height == 0 || max_width == 0 || max_height == 0 {
        return Err("图片尺寸无效，无法生成预览。".to_string());
    }

    let scale = (max_width as f64 / source_width as f64)
        .min(max_height as f64 / source_height as f64)
        .min(1.0);

    let width = (source_width as f64 * scale).round().max(1.0) as u32;
    let height = (source_height as f64 * scale).round().max(1.0) as u32;
    Ok((width.min(max_width), height.min(max_height)))
}

/// Decode a source image directly to a bounded RGBA output size.
/// WIC performs scaling before CopyPixels returns data to the application.
pub fn load_scaled_rgba(
    path: &Path,
    target_width: u32,
    target_height: u32,
) -> Result<(u32, u32, Vec<u8>), String> {
    const MAX_DECODE_PIXELS: u64 = 40_000_000;

    if target_width == 0 || target_height == 0 {
        return Err("目标图片尺寸无效。".to_string());
    }
    let pixel_count = u64::from(target_width) * u64::from(target_height);
    if pixel_count > MAX_DECODE_PIXELS || target_width > 16_384 || target_height > 16_384 {
        return Err(format!(
            "请求的图片解码尺寸过大：{} × {}；单层限制为 4000 万像素且单边不超过 16384 像素。",
            target_width, target_height
        ));
    }

    let mut wide_path: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide_path.push(0);

    let com_result = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    if com_result.is_err() && com_result != RPC_E_CHANGED_MODE {
        return Err(format!("初始化 Windows 图片组件失败：{com_result:?}"));
    }
    let _com_apartment = ComApartment {
        should_uninitialize: com_result.is_ok(),
    };

    let factory: IWICImagingFactory = unsafe {
        CoCreateInstance(
            &CLSID_WICImagingFactory,
            None::<&IUnknown>,
            CLSCTX_INPROC_SERVER,
        )
    }
    .map_err(|error| format!("创建 Windows 图片解码器失败：{error}"))?;

    let decoder = unsafe {
        factory.CreateDecoderFromFilename(
            PCWSTR(wide_path.as_ptr()),
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnDemand,
        )
    }
    .map_err(|error| format!("打开图片失败：{}：{error}", path.display()))?;

    let frame = unsafe { decoder.GetFrame(0) }
        .map_err(|error| format!("读取图片帧失败：{}：{error}", path.display()))?;

    let mut source_width = 0_u32;
    let mut source_height = 0_u32;
    unsafe { frame.GetSize(&mut source_width, &mut source_height) }
        .map_err(|error| format!("读取图片尺寸失败：{error}"))?;

    if source_width == 0 || source_height == 0 {
        return Err("图片源尺寸无效。".to_string());
    }

    let scaler = unsafe { factory.CreateBitmapScaler() }
        .map_err(|error| format!("创建图片缩放器失败：{error}"))?;
    unsafe {
        scaler.Initialize(
            &frame,
            target_width,
            target_height,
            WICBitmapInterpolationModeFant,
        )
    }
    .map_err(|error| format!("缩放图片失败：{error}"))?;

    let converter = unsafe { factory.CreateFormatConverter() }
        .map_err(|error| format!("创建图片格式转换器失败：{error}"))?;
    unsafe {
        converter.Initialize(
            &scaler,
            &GUID_WICPixelFormat32bppRGBA,
            WICBitmapDitherTypeNone,
            None::<&IWICPalette>,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
    }
    .map_err(|error| format!("转换图片像素格式失败：{error}"))?;

    let stride = target_width
        .checked_mul(4)
        .ok_or_else(|| "图片行宽超出允许范围。".to_string())?;
    let buffer_len = (stride as usize)
        .checked_mul(target_height as usize)
        .ok_or_else(|| "图片缓冲区尺寸超出允许范围。".to_string())?;

    let mut pixels = vec![0_u8; buffer_len];
    unsafe { converter.CopyPixels(std::ptr::null(), stride, &mut pixels) }
        .map_err(|error| format!("读取缩放后的图片像素失败：{error}"))?;

    Ok((target_width, target_height, pixels))
}

/// Decode only a bounded RGBA preview. The source image is never modified.
pub fn load_preview_rgba(
    path: &Path,
    max_width: u32,
    max_height: u32,
) -> Result<(u32, u32, Vec<u8>), String> {
    let (source_width, source_height) = image::image_dimensions(path)
        .map_err(|error| format!("无法读取图片尺寸 {}：{error}", path.display()))?;
    let (preview_width, preview_height) =
        preview_dimensions(source_width, source_height, max_width, max_height)?;
    load_scaled_rgba(path, preview_width, preview_height)
}

#[cfg(test)]
mod tests {
    use super::preview_dimensions;

    #[test]
    fn preview_size_is_bounded_and_keeps_wide_aspect_ratio() {
        assert_eq!(
            preview_dimensions(26_752, 15_056, 1600, 900).unwrap(),
            (1600, 900)
        );
    }

    #[test]
    fn preview_does_not_upscale_small_images() {
        assert_eq!(
            preview_dimensions(640, 480, 1600, 900).unwrap(),
            (640, 480)
        );
    }

    #[test]
    fn preview_rejects_zero_dimensions() {
        assert!(preview_dimensions(0, 100, 1600, 900).is_err());
    }
}
