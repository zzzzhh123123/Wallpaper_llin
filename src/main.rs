#![allow(static_mut_refs)]

mod desktop;

use std::{ffi::c_void, path::Path};

use windows::{
    core::{BOOL, Error, PCSTR, PCWSTR},
    Win32::{
        Foundation::{HINSTANCE, HMODULE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::{
            Direct3D::{
                D3D_DRIVER_TYPE_HARDWARE,
                D3D_FEATURE_LEVEL_11_0,
                D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
                Fxc::{D3DCompile, D3DCOMPILE_ENABLE_STRICTNESS},
                ID3DBlob,
                ID3DInclude,
            },
            Direct3D11::{
                D3D11CreateDevice,
                D3D11_BIND_SHADER_RESOURCE,
                D3D11_COMPARISON_NEVER,
                D3D11_CREATE_DEVICE_FLAG,
                D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                D3D11_SAMPLER_DESC,
                D3D11_SDK_VERSION,
                D3D11_SUBRESOURCE_DATA,
                D3D11_TEXTURE2D_DESC,
                D3D11_TEXTURE_ADDRESS_CLAMP,
                D3D11_USAGE_DEFAULT,
                D3D11_VIEWPORT,
                ID3D11ClassLinkage,
                ID3D11DepthStencilView,
                ID3D11Device,
                ID3D11DeviceContext,
                ID3D11InputLayout,
                ID3D11PixelShader,
                ID3D11RenderTargetView,
                ID3D11SamplerState,
                ID3D11ShaderResourceView,
                ID3D11Texture2D,
                ID3D11VertexShader,
            },
            Dxgi::{
                Common::{
                    DXGI_FORMAT_R8G8B8A8_UNORM,
                    DXGI_SAMPLE_DESC,
                },
                CreateDXGIFactory1,
                DXGI_PRESENT,
                DXGI_SWAP_CHAIN_DESC,
                DXGI_SWAP_EFFECT_DISCARD,
                DXGI_USAGE_RENDER_TARGET_OUTPUT,
                IDXGIAdapter,
                IDXGIFactory1,
                IDXGISwapChain,
            },
            Gdi::{HBRUSH, PAINTSTRUCT, BeginPaint, EndPaint},
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CreateWindowExW,
            DefWindowProcW,
            DispatchMessageW,
            GetClientRect,
            GetMessageW,
            IsIconic,
            PostQuitMessage,
            RegisterClassW,
            ShowWindow,
            TranslateMessage,
            CS_HREDRAW,
            CS_VREDRAW,
            CW_USEDEFAULT,
            MSG,
            SW_SHOW,
            WNDCLASSW,
            WM_DESTROY,
            WM_PAINT,
            WM_SIZE,
            WS_OVERLAPPEDWINDOW,
        },
    },
};

static mut RENDER_CONTEXT: Option<ID3D11DeviceContext> = None;
static mut RENDER_TARGET: Option<ID3D11RenderTargetView> = None;
static mut SWAP_CHAIN: Option<IDXGISwapChain> = None;
static mut WALLPAPER_VIEW: Option<ID3D11ShaderResourceView> = None;
static mut VERTEX_SHADER: Option<ID3D11VertexShader> = None;
static mut PIXEL_SHADER: Option<ID3D11PixelShader> = None;
static mut WALLPAPER_SAMPLER: Option<ID3D11SamplerState> = None;
static mut WALLPAPER_WIDTH: u32 = 0;
static mut WALLPAPER_HEIGHT: u32 = 0;

const SWAP_WIDTH: f32 = 1100.0;
const SWAP_HEIGHT: f32 = 680.0;

const SHADER_SOURCE: &str = r#"
struct VSOutput {
    float4 position : SV_POSITION;
    float2 uv : TEXCOORD0;
};

VSOutput VSMain(uint vertexId : SV_VertexID) {
    VSOutput output;

    if (vertexId == 0) {
        output.position = float4(-1.0,  1.0, 0.0, 1.0);
        output.uv = float2(0.0, 0.0);
    } else if (vertexId == 1) {
        output.position = float4( 1.0,  1.0, 0.0, 1.0);
        output.uv = float2(1.0, 0.0);
    } else if (vertexId == 2) {
        output.position = float4(-1.0, -1.0, 0.0, 1.0);
        output.uv = float2(0.0, 1.0);
    } else if (vertexId == 3) {
        output.position = float4(-1.0, -1.0, 0.0, 1.0);
        output.uv = float2(0.0, 1.0);
    } else if (vertexId == 4) {
        output.position = float4( 1.0,  1.0, 0.0, 1.0);
        output.uv = float2(1.0, 0.0);
    } else {
        output.position = float4( 1.0, -1.0, 0.0, 1.0);
        output.uv = float2(1.0, 1.0);
    }

    return output;
}

Texture2D wallpaperTexture : register(t0);
SamplerState wallpaperSampler : register(s0);

float4 PSMain(VSOutput input) : SV_TARGET {
    return wallpaperTexture.Sample(wallpaperSampler, input.uv);
}
"#;

unsafe fn compile_shader(
    source: &str,
    entry_point: &'static [u8],
    target: &'static [u8],
) -> windows::core::Result<ID3DBlob> {
    unsafe {
        let mut bytecode: Option<ID3DBlob> = None;
        let mut error_blob: Option<ID3DBlob> = None;

        let compile_result = D3DCompile(
            source.as_ptr() as *const c_void,
            source.len(),
            PCSTR(b"wallpaper.hlsl\0".as_ptr()),
            None,
            None::<&ID3DInclude>,
            PCSTR(entry_point.as_ptr()),
            PCSTR(target.as_ptr()),
            D3DCOMPILE_ENABLE_STRICTNESS,
            0,
            &mut bytecode,
            Some(&mut error_blob),
        );

        if compile_result.is_err() {
            if let Some(messages) = error_blob.as_ref() {
                let length = messages.GetBufferSize();
                if length > 0 {
                    let data = std::slice::from_raw_parts(
                        messages.GetBufferPointer() as *const u8,
                        length,
                    );
                    eprintln!("HLSL 编译信息：{}", String::from_utf8_lossy(data));
                }
            }
        }

        compile_result?;
        bytecode.ok_or_else(Error::from_thread)
    }
}

unsafe fn render_frame(hwnd: HWND) {
    unsafe {
        let (
            Some(context),
            Some(target),
            Some(swap_chain),
            Some(wallpaper_view),
            Some(vertex_shader),
            Some(pixel_shader),
            Some(sampler),
        ) = (
            RENDER_CONTEXT.as_ref(),
            RENDER_TARGET.as_ref(),
            SWAP_CHAIN.as_ref(),
            WALLPAPER_VIEW.as_ref(),
            VERTEX_SHADER.as_ref(),
            PIXEL_SHADER.as_ref(),
            WALLPAPER_SAMPLER.as_ref(),
        )
        else {
            return;
        };

        let mut client_rect = RECT::default();
        if GetClientRect(hwnd, &mut client_rect).is_err() {
            return;
        }

        let client_width = (client_rect.right - client_rect.left).max(1) as f32;
        let client_height = (client_rect.bottom - client_rect.top).max(1) as f32;
        let image_width = WALLPAPER_WIDTH as f32;
        let image_height = WALLPAPER_HEIGHT as f32;

        if image_width <= 0.0 || image_height <= 0.0 {
            return;
        }

        // DXGI 当前交换链缓冲区固定为 1100x680。
        // 根据客户区大小修正视口比例，窗口改变形状时仍尽量保持图片原始比例。
        let image_aspect = image_width / image_height;
        let viewport_aspect = image_aspect
            * (client_height / SWAP_HEIGHT)
            * (SWAP_WIDTH / client_width);

        let (viewport_width, viewport_height) =
            if viewport_aspect > SWAP_WIDTH / SWAP_HEIGHT {
                (SWAP_WIDTH, SWAP_WIDTH / viewport_aspect)
            } else {
                (SWAP_HEIGHT * viewport_aspect, SWAP_HEIGHT)
            };

        let viewport = D3D11_VIEWPORT {
            TopLeftX: (SWAP_WIDTH - viewport_width) * 0.5,
            TopLeftY: (SWAP_HEIGHT - viewport_height) * 0.5,
            Width: viewport_width,
            Height: viewport_height,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };

        context.OMSetRenderTargets(
            Some(&[Some(target.clone())]),
            None::<&ID3D11DepthStencilView>,
        );
        context.ClearRenderTargetView(target, &[0.015, 0.015, 0.02, 1.0]);
        context.RSSetViewports(Some(&[viewport]));
        context.IASetInputLayout(None::<&ID3D11InputLayout>);
        context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        context.VSSetShader(vertex_shader, None);
        context.PSSetShader(pixel_shader, None);
        context.PSSetShaderResources(0, Some(&[Some(wallpaper_view.clone())]));
        context.PSSetSamplers(0, Some(&[Some(sampler.clone())]));
        context.Draw(6, 0);

        let _ = swap_chain.Present(1, DXGI_PRESENT(0));
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_SIZE => {
            unsafe {
                if !IsIconic(hwnd).as_bool() {
                    render_frame(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_PAINT => {
            unsafe {
                let mut paint = PAINTSTRUCT::default();
                let _ = BeginPaint(hwnd, &mut paint);
                render_frame(hwnd);
                let _ = EndPaint(hwnd, &paint);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn main() -> windows::core::Result<()> {
    println!("==================================");
    println!("       Wallpaper_LLin");
    println!("       D3D11 Image Renderer");
    println!("==================================");

    let image_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets")
        .join("wallpaper")
        .join("image.png");

    let rgba_image = match image::open(&image_path) {
        Ok(image) => image.to_rgba8(),
        Err(error) => {
            eprintln!("无法读取壁纸图片：{}", image_path.display());
            eprintln!("图片解码错误：{error}");
            std::process::exit(1);
        }
    };

    let image_width = rgba_image.width();
    let image_height = rgba_image.height();
    let pixels = rgba_image.into_raw();

    if image_width == 0 || image_height == 0 {
        eprintln!("壁纸图片尺寸无效。 ");
        std::process::exit(1);
    }

    println!("Wallpaper PNG: {} x {}", image_width, image_height);

    unsafe {
        let module = GetModuleHandleW(PCWSTR::null())?;
        let instance = HINSTANCE(module.0);

        let class_name: Vec<u16> = "WallpaperLLinWindow\0".encode_utf16().collect();
        let window_title: Vec<u16> =
            "Wallpaper_LLin - Desktop Wallpaper\0".encode_utf16().collect();

        let window_class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hbrBackground: HBRUSH::default(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };

        if RegisterClassW(&window_class) == 0 {
            return Err(Error::from_thread());
        }

        let hwnd = CreateWindowExW(
            Default::default(),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(window_title.as_ptr()),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1100,
            680,
            None,
            None,
            Some(instance),
            None,
        )?;

        // Attach to the Windows desktop WorkerW layer when available.
        // If Explorer does not expose the expected WorkerW hierarchy,
        // continue in the normal preview-window mode.
        match desktop::attach_to_desktop(hwnd)? {
            Some((desktop_width, desktop_height)) => {
                println!(
                    "Desktop embedding: SUCCESS ({} x {})",
                    desktop_width, desktop_height
                );
            }
            None => {
                println!("Desktop embedding: unavailable; using preview window.");
            }
        }

        // 创建 D3D11 设备。
        let feature_levels = [D3D_FEATURE_LEVEL_11_0];
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        let mut feature_level = D3D_FEATURE_LEVEL_11_0;

        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&feature_levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            Some(&mut feature_level),
            Some(&mut context),
        )?;

        let device = device.ok_or_else(Error::from_thread)?;
        let context = context.ok_or_else(Error::from_thread)?;
        println!("D3D11 Device: SUCCESS");

        // 创建 DXGI Factory 和交换链。
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        let mut swap_desc = DXGI_SWAP_CHAIN_DESC::default();
        swap_desc.BufferDesc.Width = SWAP_WIDTH as u32;
        swap_desc.BufferDesc.Height = SWAP_HEIGHT as u32;
        swap_desc.BufferDesc.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
        swap_desc.SampleDesc = DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        };
        swap_desc.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
        swap_desc.BufferCount = 2;
        swap_desc.OutputWindow = hwnd;
        swap_desc.Windowed = BOOL(1);
        swap_desc.SwapEffect = DXGI_SWAP_EFFECT_DISCARD;

        let mut swap_chain_option: Option<IDXGISwapChain> = None;
        factory.CreateSwapChain(&device, &swap_desc, &mut swap_chain_option).ok()?;
        let swap_chain = swap_chain_option.ok_or_else(Error::from_thread)?;
        println!("DXGI SwapChain: SUCCESS");

        // 将 PNG 像素数据上传为 D3D11 纹理。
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
        device.CreateTexture2D(
            &texture_desc,
            Some(&texture_data),
            Some(&mut texture_option),
        )?;
        let image_texture = texture_option.ok_or_else(Error::from_thread)?;

        let mut view_option: Option<ID3D11ShaderResourceView> = None;
        device.CreateShaderResourceView(&image_texture, None, Some(&mut view_option))?;
        let wallpaper_view = view_option.ok_or_else(Error::from_thread)?;
        println!("PNG Texture: CREATED");

        // 运行时编译顶点着色器和像素着色器。
        let vertex_blob = compile_shader(SHADER_SOURCE, b"VSMain\0", b"vs_4_0\0")?;
        let pixel_blob = compile_shader(SHADER_SOURCE, b"PSMain\0", b"ps_4_0\0")?;

        let vertex_bytes = std::slice::from_raw_parts(
            vertex_blob.GetBufferPointer() as *const u8,
            vertex_blob.GetBufferSize(),
        );
        let pixel_bytes = std::slice::from_raw_parts(
            pixel_blob.GetBufferPointer() as *const u8,
            pixel_blob.GetBufferSize(),
        );

        let mut vertex_shader_option: Option<ID3D11VertexShader> = None;
        device.CreateVertexShader(
            vertex_bytes,
            None::<&ID3D11ClassLinkage>,
            Some(&mut vertex_shader_option),
        )?;
        let vertex_shader = vertex_shader_option.ok_or_else(Error::from_thread)?;

        let mut pixel_shader_option: Option<ID3D11PixelShader> = None;
        device.CreatePixelShader(
            pixel_bytes,
            None::<&ID3D11ClassLinkage>,
            Some(&mut pixel_shader_option),
        )?;
        let pixel_shader = pixel_shader_option.ok_or_else(Error::from_thread)?;
        println!("D3D11 Shaders: CREATED");

        // 创建线性采样器。
        let sampler_desc = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            MipLODBias: 0.0,
            MaxAnisotropy: 1,
            ComparisonFunc: D3D11_COMPARISON_NEVER,
            BorderColor: [0.0, 0.0, 0.0, 0.0],
            MinLOD: 0.0,
            MaxLOD: f32::MAX,
        };
        let mut sampler_option: Option<ID3D11SamplerState> = None;
        device.CreateSamplerState(&sampler_desc, Some(&mut sampler_option))?;
        let sampler = sampler_option.ok_or_else(Error::from_thread)?;

        // 创建渲染目标。
        let back_buffer: ID3D11Texture2D = swap_chain.GetBuffer(0)?;
        let mut target_option: Option<ID3D11RenderTargetView> = None;
        device.CreateRenderTargetView(&back_buffer, None, Some(&mut target_option))?;
        let target = target_option.ok_or_else(Error::from_thread)?;
        drop(back_buffer);
        println!("Render Target: SUCCESS");

        // 将图形资源交给窗口重绘回调。
        RENDER_CONTEXT = Some(context);
        RENDER_TARGET = Some(target);
        SWAP_CHAIN = Some(swap_chain);
        WALLPAPER_VIEW = Some(wallpaper_view);
        VERTEX_SHADER = Some(vertex_shader);
        PIXEL_SHADER = Some(pixel_shader);
        WALLPAPER_SAMPLER = Some(sampler);
        WALLPAPER_WIDTH = image_width;
        WALLPAPER_HEIGHT = image_height;

        let _ = ShowWindow(hwnd, SW_SHOW);
        render_frame(hwnd);

        println!("GPU Image Rendering: SUCCESS");
        println!("Resize, minimize and restore redraw enabled.");
        println!("Close the window to exit.");

        // Windows 消息循环。
        let mut message = MSG::default();
        loop {
            let result = GetMessageW(&mut message, None, 0, 0);
            if result.0 == 0 {
                break;
            }
            if result.0 == -1 {
                return Err(Error::from_thread());
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }

        // 退出前释放全局 COM 接口引用。
        RENDER_CONTEXT = None;
        RENDER_TARGET = None;
        SWAP_CHAIN = None;
        WALLPAPER_VIEW = None;
        VERTEX_SHADER = None;
        PIXEL_SHADER = None;
        WALLPAPER_SAMPLER = None;
        WALLPAPER_WIDTH = 0;
        WALLPAPER_HEIGHT = 0;

        let _keep_device_alive = (device, factory, image_texture, vertex_blob, pixel_blob);
    }

    println!("Wallpaper_LLin exited normally.");
    Ok(())
}