# RustWallpaper

A native Windows wallpaper application written in Rust.

## Product direction

RustWallpaper is a **single integrated application**. The default startup mode is wallpaper playback; the editor will be opened from the Windows system tray.

- One executable: `RustWallpaper.exe`
- Native rendering: Direct3D 11
- Planned editor UI: egui
- Planned content: image layers, keyframe animation, and video
- Target: Windows 10/11 x64

## Current implementation

The application reads ordered image layers from `config/layers.txt`, performs high-quality Lanczos3 scaling and alpha composition on the CPU, uploads the composed RGBA image as a Direct3D 11 texture, and renders it on the primary display. The render texture is at least 4K for smaller displays and follows larger displays up to an 8K ceiling. The first visible layer fills the scene; later layers use coordinates based on a 1920 x 1080 reference canvas. Very large source images are dimension-checked before decoding. If the layer manifest is absent, the app falls back to `assets/wallpaper/image.png`.

The current phase adds Windows desktop attachment:

- Finds the Explorer desktop host (`Progman` / `WorkerW`).
- Requests the wallpaper WorkerW host and locates the window behind desktop icons.
- Converts the renderer window to a child window and attaches it to that desktop host.
- Uses the primary display dimensions for the desktop window and an adaptive 4K-to-8K scene texture.

**Important:** WorkerW creation through message `0x052C` is an undocumented Explorer behavior, not a stable public Windows API. Shell updates or unusual desktop configurations may cause attachment to fail. The program reports an error instead of silently falling back to a normal foreground window.

This phase targets the primary display only. Multi-monitor support, recovery after Explorer restarts, pause/resume controls, system tray, editor, animation, and video are not implemented yet.

## Build

Use a Windows 10/11 x64 machine with the Rust MSVC toolchain and Visual Studio C++ build tools installed.

```powershell
cargo check
cargo build --release
```

The package name is `rustwallpaper`; Windows builds produce `RustWallpaper.exe`.

## Run

Run from PowerShell:

```powershell
cargo run --release
```

The wallpaper is rendered behind desktop icons. During this development phase there is no tray exit command; press Ctrl+C in the same PowerShell window to stop the process, or end `RustWallpaper.exe` from Task Manager.

## Configuration

Default application settings are stored in `config/wallpaper.json`. The versioned configuration is a starting point and is not fully connected to runtime loading yet.

## Development phases

1. Project bootstrap and baseline build — complete
2. Direct3D 11 renderer module organization — complete
3. Windows desktop wallpaper attachment — implementation in progress; local validation required
4. Multi-layer image composition — adaptive 4K-to-8K output and high-quality Lanczos3 scaling implemented; local validation required
5. Keyframe animation
6. Video playback and mixed animation
7. egui editor and system-tray controls
8. Performance tuning and packaging

Keep each phase independently buildable and testable.

## Image layers

Edit `config/layers.txt` to define the scene. Each non-comment line uses:

```text
image-path|x|y|opacity|visible
```

- Paths are relative to the project root unless absolute.
- Coordinates are pixels from the top-left corner of a 1920 x 1080 reference canvas and are scaled for the output texture.
- Opacity is from `0` (transparent) to `255` (opaque).
- Visibility accepts `true` or `false`.
- Layers are drawn in file order: later lines appear above earlier lines.
- Use the background as the first visible layer, then transparent PNG character/foreground images on later lines. The background is scaled to cover the output; later layers are scaled from the 1920 x 1080 reference canvas.

Example:

```text
assets/wallpaper/background.png|0|0|255|true
assets/wallpaper/character.png|500|120|255|true
assets/wallpaper/foreground.png|0|0|220|true
```

The example paths are placeholders; add your own image files before enabling those lines. The repository's default manifest references the existing `image.png`.
