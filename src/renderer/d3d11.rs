#![allow(static_mut_refs)]

use std::{collections::VecDeque, ffi::c_void, path::{Path, PathBuf}};

use image::RgbaImage;

use crate::{
    animation_player::AnimationPlayer,
    scene::{AnimatedScene, ImageLayer, ImageScene},
    frame_cache::{FrameCache, FrameCacheWorker},
};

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
                D3D11_COMPARISON_NEVER,
                D3D11_CREATE_DEVICE_FLAG,
                D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                D3D11_SAMPLER_DESC,
                D3D11_SDK_VERSION,
                D3D11_TEXTURE_ADDRESS_CLAMP,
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
            MSG,
            SW_SHOW,
            WNDCLASSW,
            KillTimer,
            SetTimer,
            WM_DESTROY,
            WM_PAINT,
            WM_SIZE,
            WM_TIMER,
            WS_OVERLAPPEDWINDOW,
        },
    },
};

static mut RENDER_DEVICE: Option<ID3D11Device> = None;
static mut RENDER_CONTEXT: Option<ID3D11DeviceContext> = None;
static mut RENDER_TARGET: Option<ID3D11RenderTargetView> = None;
static mut SWAP_CHAIN: Option<IDXGISwapChain> = None;
static mut WALLPAPER_VIEW: Option<ID3D11ShaderResourceView> = None;
static mut VERTEX_SHADER: Option<ID3D11VertexShader> = None;
static mut PIXEL_SHADER: Option<ID3D11PixelShader> = None;
static mut WALLPAPER_SAMPLER: Option<ID3D11SamplerState> = None;
static mut WALLPAPER_WIDTH: u32 = 0;
static mut WALLPAPER_HEIGHT: u32 = 0;
static mut ANIMATED_TEXTURE: Option<ID3D11Texture2D> = None;
static mut ANIMATED_SCENE: Option<AnimatedScene> = None;
static mut ANIMATION_PLAYER: Option<AnimationPlayer> = None;
static mut ANIMATION_LAYERS: Option<Vec<ImageLayer>> = None;
static mut ACTIVE_FRAME_CACHE: Option<FrameCache> = None;
static mut FRAME_CACHE_WORKER: Option<FrameCacheWorker> = None;
static mut CACHE_READY_FRAMES: VecDeque<(u64, RgbaImage)> = VecDeque::new();
static mut CACHE_CURRENT_FRAME: Option<(u64, RgbaImage)> = None;
const ANIMATION_TIMER_ID: usize = 1;
static mut ANIMATION_INTERVAL_MS: u32 = 33;

static mut SWAP_WIDTH: f32 = 1100.0;
static mut SWAP_HEIGHT: f32 = 680.0;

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

        // 交换链缓冲区在启动时按主显示器尺寸创建。
        // 依据客户区与缓冲区尺寸计算视口，保持图片原始比例。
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

unsafe fn update_animation_frame(hwnd: HWND) {
    unsafe {
        let (Some(context), Some(texture), Some(player)) = (
            RENDER_CONTEXT.as_ref(),
            ANIMATED_TEXTURE.as_ref(),
            ANIMATION_PLAYER.as_ref(),
        ) else { return; };

        let mut cached_frame: Option<RgbaImage> = None;
        let mut cache_failed = false;
        if let (Some(cache), Some(worker)) = (
            ACTIVE_FRAME_CACHE.as_ref(),
            FRAME_CACHE_WORKER.as_ref(),
        ) {
            let frame_count = cache.manifest.frame_count.max(1);
            let frame_index = (player.timeline_time_ms()
                .saturating_mul(u64::from(cache.manifest.fps))
                / 1_000)
                .min(frame_count - 1);
            let next_to_prefetch = CACHE_CURRENT_FRAME.as_ref()
                .filter(|(index, _)| *index == frame_index)
                .map_or(frame_index, |_| (frame_index + 1) % frame_count);
            worker.prefetch_three(next_to_prefetch, frame_count);

            while let Some((index, decoded)) = worker.try_receive() {
                match decoded {
                    Ok(frame) => {
                        if index == frame_index {
                            CACHE_CURRENT_FRAME = Some((index, frame));
                        } else if CACHE_READY_FRAMES.len() < 3 {
                            CACHE_READY_FRAMES.push_back((index, frame));
                        }
                    }
                    Err(error) => {
                        eprintln!("读取动画缓存帧失败：{error}");
                        cache_failed = true;
                    }
                }
            }
            if let Some(position) = CACHE_READY_FRAMES.iter().position(|(index, _)| *index == frame_index) {
                if let Some((index, frame)) = CACHE_READY_FRAMES.remove(position) {
                    CACHE_CURRENT_FRAME = Some((index, frame));
                }
            }
            if !cache_failed {
                if let Some((_, frame)) = CACHE_CURRENT_FRAME.as_ref() {
                    cached_frame = Some(frame.clone());
                }
            }
        }

        let frame = if let Some(frame) = cached_frame {
            frame
        } else if let (Some(scene), Some(layers)) = (
            ANIMATED_SCENE.as_ref(),
            ANIMATION_LAYERS.as_ref(),
        ) {
            let states = player.states_for_layers(layers);
            match scene.compose_frame(&states) {
                Ok(frame) => frame,
                Err(error) => {
                    eprintln!("动画帧合成失败：{error}");
                    return;
                }
            }
        } else {
            if cache_failed {
                eprintln!("缓存帧不可用，且原始图层素材无法实时合成。");
            }
            return;
        };

        context.PSSetShaderResources(0, Some(&[None]));
        context.UpdateSubresource(
            texture,
            0,
            None,
            frame.as_raw().as_ptr() as *const c_void,
            frame.width().saturating_mul(4),
            frame.as_raw().len().min(u32::MAX as usize) as u32,
        );

        let finished = player.is_finished();
        render_frame(hwnd);
        if finished {
            let _ = KillTimer(Some(hwnd), ANIMATION_TIMER_ID);
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == crate::system::tray::CALLBACK_MESSAGE {
        if let Some(result) = crate::system::tray::handle_message(hwnd, lparam) {
            return result;
        }
    }

    if message == crate::system::tray::PLAYER_CONTROL_MESSAGE {
        unsafe {
            if let Some(player) = ANIMATION_PLAYER.as_mut() {
                if wparam.0 != 0 {
                    player.pause();
                    let _ = KillTimer(Some(hwnd), ANIMATION_TIMER_ID);
                } else {
                    player.resume();
                    let _ = SetTimer(Some(hwnd), ANIMATION_TIMER_ID, ANIMATION_INTERVAL_MS, None);
                    update_animation_frame(hwnd);
                }
            }
        }
        return LRESULT(0);
    }

    if message == crate::system::tray::PLAYER_REFRESH_MESSAGE {
        unsafe {
            let project_root = Path::new(env!("CARGO_MANIFEST_DIR"));
            let manifest_path = project_root.join("config").join("layers.txt");
            match ImageScene::from_manifest(
                WALLPAPER_WIDTH,
                WALLPAPER_HEIGHT,
                &manifest_path,
                project_root,
            ) {
                Ok(scene) => match scene.prepare_animated() {
                    Ok(animated_scene) => {
                        ANIMATION_LAYERS = Some(scene.layers.clone());
                        ANIMATED_SCENE = Some(animated_scene);
                        if let Some(player) = ANIMATION_PLAYER.as_mut() {
                            player.reload(project_root);
                            ANIMATION_INTERVAL_MS = player.frame_interval()
                                .as_millis().clamp(1, u128::from(u32::MAX)) as u32;
                            let paused = player.is_paused();
                            let mut refreshed_cache = crate::frame_cache::load_active_frame_cache(
                                project_root,
                                WALLPAPER_WIDTH,
                                WALLPAPER_HEIGHT,
                                player.document(),
                            ).ok();
                            let cached_frame = refreshed_cache.as_ref()
                                .and_then(|cache| crate::frame_cache::decode_frame(cache, 0).ok());
                            if cached_frame.is_none() {
                                refreshed_cache = None;
                            }
                            FRAME_CACHE_WORKER = refreshed_cache.clone().map(FrameCacheWorker::new);
                            ACTIVE_FRAME_CACHE = refreshed_cache;
                            CACHE_READY_FRAMES.clear();
                            CACHE_CURRENT_FRAME = cached_frame.map(|frame| (0, frame));
                            if let (Some(cache), Some(worker)) = (
                                ACTIVE_FRAME_CACHE.as_ref(), FRAME_CACHE_WORKER.as_ref(),
                            ) {
                                worker.prefetch_three(1, cache.manifest.frame_count);
                            }
                            let states = player.states_for_layers(
                                ANIMATION_LAYERS.as_deref().unwrap_or(&[]),
                            );
                            if let Some(scene) = ANIMATED_SCENE.as_ref() {
                                let frame_result = if let Some((_, frame)) = CACHE_CURRENT_FRAME.as_ref() {
                                    Ok(frame.clone())
                                } else {
                                    scene.compose_frame(&states)
                                };
                                match frame_result {
                                    Ok(frame) => {
                                        if let Some(context) = RENDER_CONTEXT.as_ref() {
                                            // 先解除旧 SRV 绑定。若画布尺寸改变，必须连同
                                            // Texture2D 与 SRV 一起重建，不能向旧尺寸纹理写入。
                                            context.PSSetShaderResources(0, Some(&[None]));
                                            let dimensions_changed =
                                                frame.width() != WALLPAPER_WIDTH
                                                    || frame.height() != WALLPAPER_HEIGHT;
                                            if dimensions_changed {
                                                if let Some(device) = RENDER_DEVICE.as_ref() {
                                                    match super::texture::create_rgba_texture_resource(
                                                        device,
                                                        frame.width(),
                                                        frame.height(),
                                                        frame.as_raw(),
                                                    ) {
                                                        Ok((new_texture, new_view)) => {
                                                            ANIMATED_TEXTURE = Some(new_texture);
                                                            WALLPAPER_VIEW = Some(new_view);
                                                            WALLPAPER_WIDTH = frame.width();
                                                            WALLPAPER_HEIGHT = frame.height();
                                                        }
                                                        Err(error) => {
                                                            eprintln!("重建桌面纹理失败：{error}");
                                                            return LRESULT(0);
                                                        }
                                                    }
                                                } else {
                                                    eprintln!("重建桌面纹理失败：D3D11 设备不可用");
                                                    return LRESULT(0);
                                                }
                                            } else if let Some(texture) = ANIMATED_TEXTURE.as_ref() {
                                                context.UpdateSubresource(
                                                    texture,
                                                    0,
                                                    None,
                                                    frame.as_raw().as_ptr() as *const c_void,
                                                    frame.width().saturating_mul(4),
                                                    frame.as_raw().len().min(u32::MAX as usize) as u32,
                                                );
                                            }
                                        }
                                        if !paused {
                                            let _ = KillTimer(Some(hwnd), ANIMATION_TIMER_ID);
                                            let _ = SetTimer(
                                                Some(hwnd),
                                                ANIMATION_TIMER_ID,
                                                ANIMATION_INTERVAL_MS,
                                                None,
                                            );
                                        }
                                        render_frame(hwnd);
                                    }
                                    Err(error) => eprintln!("刷新动画首帧失败：{error}"),
                                }
                            }
                        }
                    }
                    Err(error) => eprintln!("重新加载图层缓存失败：{error}"),
                },
                Err(error) => eprintln!("重新读取图层清单失败：{error}"),
            }
        }
        return LRESULT(0);
    }

    match message {
        WM_SIZE => {
            unsafe {
                if !IsIconic(hwnd).as_bool() {
                    render_frame(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == ANIMATION_TIMER_ID => {
            unsafe { update_animation_frame(hwnd); }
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
                crate::system::tray::remove(hwnd);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

pub fn run() -> windows::core::Result<()> { run_with_root(None) }

pub fn run_with_root(project_root: Option<PathBuf>) -> windows::core::Result<()> {
    println!("==================================");
    println!("       RustWallpaper");
    println!("       D3D11 Desktop Wallpaper");
    println!("==================================");

    let project_root = project_root.unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    let image_path = project_root
        .join("assets")
        .join("wallpaper")
        .join("image.png");

    let (screen_width, screen_height) = crate::system::desktop::primary_screen_size();

    unsafe {
        SWAP_WIDTH = screen_width as f32;
        SWAP_HEIGHT = screen_height as f32;
        let module = GetModuleHandleW(PCWSTR::null())?;
        let instance = HINSTANCE(module.0);

        let class_name: Vec<u16> = "WallpaperLLinWindow\0".encode_utf16().collect();
        let window_title: Vec<u16> =
            "RustWallpaper - Desktop Wallpaper\0".encode_utf16().collect();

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
            0,
            0,
            screen_width,
            screen_height,
            None,
            None,
            Some(instance),
            None,
        )?;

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

        // 根据显示器选择高质量场景纹理：至少 4K，最高 8K。
        // 窗口和交换链仍使用显示器原生尺寸，场景纹理负责高质量缩放。
        let (render_width, render_height) =
            ImageScene::recommended_render_size(screen_width as u32, screen_height as u32);
        println!(
            "Adaptive wallpaper texture: {} x {} (display: {} x {})",
            render_width, render_height, screen_width, screen_height
        );

        // 优先加载与当前配置匹配的完整帧缓存。缓存可用时，即使原始图片丢失，
        // 也能先启动播放；缓存缺帧时再尝试使用原始素材实时合成。
        let animation_player = AnimationPlayer::load(&project_root);
        let mut active_cache = crate::frame_cache::load_active_frame_cache(
            &project_root,
            render_width,
            render_height,
            animation_player.document(),
        ).ok();
        let mut initial_cached_frame = active_cache.as_ref()
            .and_then(|cache| crate::frame_cache::decode_frame(cache, 0).ok());
        if initial_cached_frame.is_none() {
            active_cache = None;
        }

        let manifest_path = project_root.join("config").join("layers.txt");
        let scene_result = if manifest_path.exists() {
            ImageScene::from_manifest(
                render_width, render_height, &manifest_path, &project_root,
            )
        } else {
            let mut fallback = ImageScene::new(render_width, render_height);
            fallback.add_layer(ImageLayer::new(&image_path));
            Ok(fallback)
        };
        let (animated_scene, animation_layers) = match scene_result {
            Ok(scene) => match scene.prepare_animated() {
                Ok(animated) => (Some(animated), Some(scene.layers.clone())),
                Err(error) => {
                    eprintln!("动画图层缓存准备失败：{error}");
                    (None, None)
                }
            },
            Err(error) => {
                eprintln!("原始图层素材不可用：{error}");
                (None, None)
            }
        };

        let composed_image = if let Some(frame) = initial_cached_frame.take() {
            println!("Using pre-rendered animation frame cache.");
            frame
        } else if let (Some(scene), Some(layers)) = (
            animated_scene.as_ref(), animation_layers.as_deref(),
        ) {
            let states = animation_player.states_for_layers(layers);
            scene.compose_frame(&states).map_err(|error| {
                eprintln!("动画首帧合成失败：{error}");
                Error::from_thread()
            })?
        } else {
            eprintln!("缓存首帧不可用，且原始素材无法实时合成。");
            return Err(Error::from_thread());
        };
        let cache_worker = active_cache.clone().map(FrameCacheWorker::new);
        let image_width = composed_image.width();
        let image_height = composed_image.height();
        let (animated_texture, wallpaper_view) = super::texture::create_rgba_texture_resource(
            &device,
            image_width,
            image_height,
            composed_image.as_raw(),
        )?;
        println!("Scene layers: {}", animation_layers.as_ref().map_or(0, Vec::len));
        println!("Composed wallpaper: {} x {}", image_width, image_height);
        println!("D3D11 RGBA Scene Texture: CREATED");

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
        RENDER_DEVICE = Some(device.clone());
        RENDER_CONTEXT = Some(context);
        RENDER_TARGET = Some(target);
        SWAP_CHAIN = Some(swap_chain);
        WALLPAPER_VIEW = Some(wallpaper_view);
        VERTEX_SHADER = Some(vertex_shader);
        PIXEL_SHADER = Some(pixel_shader);
        WALLPAPER_SAMPLER = Some(sampler);
        WALLPAPER_WIDTH = image_width;
        WALLPAPER_HEIGHT = image_height;
        ANIMATED_TEXTURE = Some(animated_texture);
        ANIMATED_SCENE = animated_scene;
        ANIMATION_PLAYER = Some(animation_player);
        ANIMATION_LAYERS = animation_layers;
        ACTIVE_FRAME_CACHE = active_cache;
        FRAME_CACHE_WORKER = cache_worker;
        CACHE_READY_FRAMES.clear();
        CACHE_CURRENT_FRAME = if ACTIVE_FRAME_CACHE.is_some() {
            Some((0, composed_image.clone()))
        } else { None };
        if let (Some(cache), Some(worker)) = (
            ACTIVE_FRAME_CACHE.as_ref(), FRAME_CACHE_WORKER.as_ref(),
        ) {
            worker.prefetch_three(1, cache.manifest.frame_count);
        }

        crate::system::desktop::attach_to_desktop(hwnd, screen_width, screen_height)?;
        if let Err(error) = crate::system::tray::install(hwnd) {
            eprintln!("托盘图标暂时不可用，壁纸仍会继续播放：{error}");
        }
        let _ = ShowWindow(hwnd, SW_SHOW);
        render_frame(hwnd);
        ANIMATION_INTERVAL_MS = ANIMATION_PLAYER
            .as_ref()
            .map(|player| player.frame_interval().as_millis().clamp(1, u128::from(u32::MAX)) as u32)
            .unwrap_or(33);
        if SetTimer(Some(hwnd), ANIMATION_TIMER_ID, ANIMATION_INTERVAL_MS, None) == 0 {
            eprintln!("无法启动动画定时器，当前壁纸将保持首帧显示。");
        }

        println!("GPU Desktop Wallpaper Rendering: SUCCESS");
        println!("Primary display: {} x {}", screen_width, screen_height);
        println!("Wallpaper is attached behind desktop icons.");
        println!("Close the process from Task Manager to exit during this phase.");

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
        RENDER_DEVICE = None;
        RENDER_CONTEXT = None;
        RENDER_TARGET = None;
        SWAP_CHAIN = None;
        WALLPAPER_VIEW = None;
        VERTEX_SHADER = None;
        PIXEL_SHADER = None;
        WALLPAPER_SAMPLER = None;
        WALLPAPER_WIDTH = 0;
        WALLPAPER_HEIGHT = 0;
        ANIMATED_TEXTURE = None;
        ANIMATED_SCENE = None;
        ANIMATION_PLAYER = None;
        ANIMATION_LAYERS = None;

        let _keep_device_alive = (device, factory, vertex_blob, pixel_blob);
    }

    println!("RustWallpaper exited normally.");
    Ok(())
}