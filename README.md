# RustWallpaper

A native Windows wallpaper application written in Rust.

## Product direction

RustWallpaper is a single integrated application. Normal startup plays the wallpaper; the visual editor can currently be launched with `--editor`. System-tray access will be connected in a later milestone.

- One executable: `RustWallpaper.exe`
- Desktop wallpaper renderer: Direct3D 11
- Visual editor: egui
- Target: Windows 10/11 x64

## Current implementation

The wallpaper renderer loads ordered image layers from `config/layers.txt`, uses Windows Imaging Component (WIC) to decode each layer directly at a bounded output size, performs alpha composition, uploads the result to a Direct3D 11 texture, and attaches the renderer behind desktop icons using the Explorer WorkerW host. Output textures adapt from 4K to an 8K ceiling.

The first visible layer fills the scene. Later layers use a 1920 x 1080 reference canvas. Layer manifests support both the legacy five-column format and the six-column format with a scale multiplier.

## Visual editor (first milestone)

Build and launch the editor:

```powershell
cargo run --release -- --editor
```

- Import PNG/JPG/BMP files using the file picker or drag files into the editor window.
- Select, move, resize, show/hide, reorder, and adjust opacity for image layers.
- Toggle a reference grid and center the selected layer.
- Save edits back to `config/layers.txt`.
- Apply saves the project and starts the normal wallpaper process.

The editor uses WIC to scale images during decoding and copies only bounded RGBA preview pixels into memory. Original image files remain unchanged. Wallpaper composition also decodes layers at their target output sizes instead of first allocating full-resolution RGBA copies. The current editor milestone is a functional first pass. Undo/redo, system-tray launch, live updates to an already-running wallpaper process, and animation controls are future work.

## Build

Use Windows 10/11 x64 with the Rust MSVC toolchain and Visual Studio C++ build tools:

```powershell
cargo fmt --check
cargo check
cargo test
cargo build --release
```

## Run wallpaper playback

```powershell
cargo run --release
```

## Layer manifest

Each non-comment line uses:

```text
image-path|x|y|opacity|visible|scale
```

The final `scale` column is optional for older manifests. Coordinates use the 1920 x 1080 reference canvas. Layers are composited in file order; later layers appear above earlier layers.

## Development phases

1. Project bootstrap and baseline build — complete
2. Direct3D 11 renderer organization — complete
3. Windows desktop attachment — implemented and locally validated
4. Adaptive high-resolution multi-layer composition — implementation present; continue visual multi-layer validation
5. Visual image-layer editor — first implementation pass
6. Keyframe animation
7. Video playback and mixed animation
8. System tray, performance tuning, and packaging

Keep each milestone independently buildable and testable.
