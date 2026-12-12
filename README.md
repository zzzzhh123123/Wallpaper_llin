# RustWallpaper

A native Windows wallpaper application written in Rust.

## Product direction

RustWallpaper is a **single integrated application**. The default startup mode is wallpaper playback; the editor will be opened from the Windows system tray.

- One executable: `RustWallpaper.exe`
- Native rendering: Direct3D 11
- Planned editor UI: egui
- Planned content: image layers, keyframe animation, and video
- Target: Windows 10/11 x64

## Current baseline

The repository already contains a working Direct3D 11 image-preview prototype in `src/main.rs`. It loads `assets/wallpaper/image.png`, creates a D3D11 device and swap chain, uploads the image as a texture, and draws it in a resizable preview window.

The current program is still a **preview window**, not yet a desktop wallpaper host. System-tray startup, desktop attachment, the editor, animation, and video will be added in later phases. This distinction is intentional so each stage can be compiled and tested independently.

## Build

Use a Windows 10/11 x64 machine with the Rust MSVC toolchain and Visual Studio C++ build tools installed.

```powershell
cargo check
cargo build --release
```

The package name is `rustwallpaper`; Windows builds produce `RustWallpaper.exe`.

## Run

```powershell
cargo run
```

At this bootstrap stage, running the program opens the existing D3D11 image-preview window. Close the window to exit.

## Configuration

Default application settings are stored in `config/wallpaper.json`. The configuration is a versioned starting point and will be connected to runtime loading in a later phase.

## Development phases

1. Project bootstrap and baseline build
2. Direct3D 11 renderer module organization (in progress)
3. Windows desktop wallpaper attachment
4. Multi-layer image composition
5. Keyframe animation
6. Video playback and mixed animation
7. egui editor and system-tray controls
8. Performance tuning and packaging

Keep each phase independently buildable and testable. Existing working D3D11 code should be preserved while it is gradually moved into modules.
