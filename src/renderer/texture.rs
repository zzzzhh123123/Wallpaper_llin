use std::{ffi::c_void, path::Path};

use windows::{
    core::Error,
    Win32::{
        Graphics::{
            Direct3D11::{
                D3D11_BIND_SHADER_RESOURCE,
                D3D11_SUBRESOURCE_DATA,
                D3D11_TEXTURE2D_DESC,
                D3D11_USAGE_DEFAULT,
                ID3D11Device,
                ID3D11ShaderResourceView,
                ID3D11Texture2D,
            },
            Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC},
        },
    },
};

/// 从 RGBA 像素缓冲区创建 D3D11 纹理及其 Shader Resource View。
pub fn create_rgba_texture(
    device: &ID3D11Device,
    image_width: u32,
    image_height: u32,
    pixels: &[u8],
) -> windows::core::Result<(ID3D11ShaderResourceView, u32, u32)> {
    let expected_len = (image_width as usize)
        .checked_mul(image_height as usize)
        .and_then(|size| size.checked_mul(4))
        .ok_or_else(Error::from_thread)?;

    if image_width == 0 || image_height == 0 || pixels.len() != expected_len {
        eprintln!("RGBA 纹理尺寸或像素数据长度无效。");
        return Err(Error::from_thread());
    }

    let texture_desc = D3D11_TEXTURE2D_DESC {
        Width: image_width,
        Height: image_height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };

    let texture_data = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixels.as_ptr() as *const c_void,
        SysMemPitch: image_width * 4,
        SysMemSlicePitch: pixels.len() as u32,
    };

    let mut texture_option: Option<ID3D11Texture2D> = None;
    unsafe {
        device.CreateTexture2D(
            &texture_desc,
            Some(&texture_data),
            Some(&mut texture_option),
        )?;
    }
    let image_texture = texture_option.ok_or_else(Error::from_thread)?;

    let mut view_option: Option<ID3D11ShaderResourceView> = None;
    unsafe {
        device.CreateShaderResourceView(&image_texture, None, Some(&mut view_option))?;
    }
    let wallpaper_view = view_option.ok_or_else(Error::from_thread)?;

    Ok((wallpaper_view, image_width, image_height))
}

/// 创建可由 CPU 每帧更新的场景纹理，同时保留纹理资源和 SRV。
pub fn create_rgba_texture_resource(
    device: &ID3D11Device,
    image_width: u32,
    image_height: u32,
    pixels: &[u8],
) -> windows::core::Result<(ID3D11Texture2D, ID3D11ShaderResourceView)> {
    let (view, _, _) = create_rgba_texture(device, image_width, image_height, pixels)?;
    // 通过 SRV 获取其底层资源，避免重复创建纹理。
    let mut resource: Option<windows::Win32::Graphics::Direct3D11::ID3D11Resource> = None;
    unsafe { view.GetResource(&mut resource) };
    let resource = resource.ok_or_else(Error::from_thread)?;
    let texture = resource.cast::<ID3D11Texture2D>()?;
    Ok((texture, view))
}

/// 从 PNG 文件创建 D3D11 纹理及其 Shader Resource View。
pub fn load_png_texture(
    device: &ID3D11Device,
    image_path: &Path,
) -> windows::core::Result<(ID3D11ShaderResourceView, u32, u32)> {
    let rgba_image = match image::open(image_path) {
        Ok(image) => image.to_rgba8(),
        Err(error) => {
            eprintln!("无法读取壁纸图片：{}", image_path.display());
            eprintln!("图片解码错误：{error}");
            return Err(Error::from_thread());
        }
    };

    let image_width = rgba_image.width();
    let image_height = rgba_image.height();
    create_rgba_texture(device, image_width, image_height, rgba_image.as_raw())
}
