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

The application loads `assets/wallpaper/image.png`, creates a Direct3D 11 device and swap chain, uploads the image as a GPU texture, and renders it at the primary display resolution.

The current phase adds Windows desktop attachment:

- Finds the Explorer desktop host (`Progman` / `WorkerW`).
- Requests the wallpaper WorkerW host and locates the window behind desktop icons.
- Converts the renderer window to a child window and attaches it to that desktop host.
- Uses the primary display dimensions for the initial render surface.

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
4. Multi-layer image composition — foundational scene/layer model and CPU alpha composition in progress
5. Keyframe animation
6. Video playback and mixed animation
7. egui editor and system-tray controls
8. Performance tuning and packaging

Keep each phase independently buildable and testable.
