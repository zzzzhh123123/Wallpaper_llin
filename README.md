# RustWallpaper

RustWallpaper is a unified Windows live-wallpaper application written in Rust.

## Product direction

This is one integrated product with two modes, not two separate applications:

- **Normal startup:** play the current live wallpaper only. The editor UI and its preview textures are not created, keeping background memory use low.
- **Editor mode:** launch the visual editor only when requested from the system tray (or with `--editor` during development).
- Both modes use the same `RustWallpaper.exe` executable.

The playback process owns the desktop renderer and Windows notification-area icon. The editor is an on-demand child process; closing the editor does not stop wallpaper playback.

## Current implementation

- Direct3D 11 desktop renderer attached behind desktop icons using the Explorer WorkerW host.
- Ordered image layers loaded from `config/layers.txt`.
- Windows Imaging Component (WIC) decodes large source images directly to bounded output sizes.
- Alpha composition and adaptive 4K-to-8K output texture sizing.
- Image-layer editor with import, drag/drop, move, resize, visibility, order, opacity, snapping, grid, save, and apply.
- Phase 6 adds a Windows system-tray controller with pause/resume, open-editor, and exit commands; playback/editor lifecycle has been locally validated.
- Phase 7 begins with a shared, versioned keyframe data model, validation, JSON serialization, and deterministic interpolation engine.

The first manifest layer is the designated background layer. Later layers use a 1920 x 1080 reference canvas. Layer manifests support both the legacy five-column format and the six-column format with a scale multiplier.

## Editor

Launch manually during development:

```powershell
cargo run --release -- --editor
```

Normal wallpaper playback:

```powershell
cargo run --release
```

When launched normally, the editor is not initialized. Right-click the tray icon to pause/resume playback, open the editor, or exit.

## Animation editor — core product requirement

Animation is a required part of RustWallpaper, not an optional add-on. The editor and playback engine will be developed together so that an animation created in the editor is the same animation played on the desktop.

The planned animation workspace includes:

- A timeline with duration, frame rate, playhead, preview playback, and loop control.
- Independent keyframe tracks for each image layer.
- Keyframes for position (X/Y), scale, opacity, and visibility; rotation can be added once the transform renderer supports it.
- Linear, hold/step, and eased interpolation.
- Add, move, edit, and delete keyframes, with copy/paste and undo/redo added as the editor matures.
- Save animation data alongside the layer manifest and preview the same timing in the desktop player.

The runtime will use a time-based animation clock and GPU-side per-layer transforms, rather than re-decoding full-size source images on every frame. This keeps the large-image memory improvements and avoids expensive full-scene CPU recomposition for every animation frame.

## Build and validate

Use Windows 10/11 x64 with the Rust MSVC toolchain and Visual Studio C++ build tools:

```powershell
cargo fmt --all -- --check
cargo check
cargo test
cargo build --release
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
3. Windows desktop attachment — locally validated
4. Adaptive high-resolution multi-layer composition — locally validated for the user's large-image workflow
5. Visual image-layer editor — core static editing validated
6. Windows system tray and playback/editor lifecycle — locally validated
7. Keyframe animation system — data model and evaluator in progress; timeline UI and GPU playback integration next
8. Video playback, mixed media, performance tuning, and packaging

Each milestone must remain independently buildable and testable.


## Pre-rendered animation cache

The timeline editor builds a disk-backed JPEG frame cache after saving. The
desktop player validates the active cache against the saved animation and layer
configuration, then decodes frames on a background worker with bounded
three-frame queues. Missing or damaged cached frames fall back to real-time
composition when the original layer images are available. Cache files are
stored under `cache/animation` and are not subject to a total-size cap.
