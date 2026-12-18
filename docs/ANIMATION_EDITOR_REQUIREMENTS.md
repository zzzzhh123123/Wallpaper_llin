# Animation editor and playback requirements

This document defines a core product capability for RustWallpaper. The editor is not only a static image compositor: it must let users create animations that the desktop player can reproduce.

## Product modes and memory policy

- Default process startup enters playback mode only.
- The egui editor, image preview textures, timeline widgets, and editing-only state are initialized only after the user chooses **Open editor** from the tray (or passes `--editor` in development).
- Playback and editor remain modes of the same `RustWallpaper.exe`.
- The editor can close without stopping playback.

## Timeline

The animation workspace should provide:

- A visible time ruler and draggable playhead.
- Configurable animation duration and frame rate.
- Play, pause, stop, loop, and current-time display.
- Timeline zoom and horizontal scrolling.
- A preview that evaluates the same animation data and interpolation rules as desktop playback.

## Per-layer animation tracks

Each layer can have independent keyframes for:

| Property | Meaning |
|---|---|
| X / Y | Layer position on the 1920 × 1080 reference canvas |
| Scale | Uniform layer scale |
| Opacity | Normalized alpha from 0.0 to 1.0 (the UI may display a percentage) |
| Visibility | Discrete visible/hidden state |
| Rotation | Planned after the renderer supports per-layer transforms |

A keyframe stores its time, property values, and interpolation mode. The first implementation should support linear, step/hold, and ease-in/ease-out interpolation. Discrete visibility changes use step interpolation.

## Editing workflow

1. Select a layer.
2. Move the playhead to a time.
3. Change one or more layer properties.
4. Add a keyframe for the changed properties.
5. Move to another time and create another keyframe.
6. Preview, adjust timing/interpolation, save, and apply to desktop.

The UI should make it clear which properties are animated and which remain constant. Editing a value at a time that already has a keyframe updates that keyframe rather than creating ambiguous duplicates.

## Data and runtime architecture

- Keep static layer configuration in `config/layers.txt`.
- Store animation timing and keyframes in a versioned `config/animation.json` file.
- Use stable layer identifiers rather than relying on layer list indices, so reordering layers does not detach animation tracks.
- Use a monotonic clock for playback time; loop by wrapping elapsed time to the configured duration.
- Evaluate tracks deterministically at any requested time, including scrubbing backward.
- Decode and upload each source layer once. Apply animated position, scale, opacity, and visibility in the GPU renderer. Do not decode full-resolution source files or recompose the entire scene on every frame.
- The editor preview and desktop player must share the same animation evaluator and data format.

## Current animation data model

The first engine milestone defines a versioned JSON document with a duration, FPS, loop mode, per-layer tracks, and timestamped keyframes. Each keyframe can independently set X, Y, scale, opacity, rotation, and visibility; omitted properties remain unchanged. Supported interpolation modes are linear, step, and ease-in-out. The evaluator is independent of egui and D3D11 so both the editor preview and desktop player can call the same code.

The current schema uses stable string layer IDs. Connecting those IDs to the editor's persisted layer records is part of the next integration step; the timeline UI and GPU playback are not yet implemented.

## Delivery order

1. Animation data types, validation, serialization, and unit tests.
2. Timeline UI and per-layer keyframe editing.
3. Editor preview playback and scrubbing.
4. GPU per-layer renderer and desktop playback clock.
5. Apply/save/reload integration and performance validation.
6. Rotation and additional effects after the transform pipeline is stable.

## Acceptance criteria

- A project with no animation behaves exactly like the current static wallpaper.
- A saved keyframe animation looks the same in the editor preview and desktop playback.
- Playback loops smoothly at the configured duration.
- Opening the editor does not cause the normal playback process to initialize a second editor instance.
- Closing the editor leaves playback running.
- Large source images retain bounded decoding and do not require full-resolution RGBA copies for every frame.
