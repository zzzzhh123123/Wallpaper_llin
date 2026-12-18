# AI-assisted animation workflow

This document defines a provider-neutral workflow for creating RustWallpaper animations with external AI tools. It is designed for users who have separate background and character images and do not know how to author keyframes manually.

## Product principle

RustWallpaper remains the project editor and playback runtime. External AI tools may propose motion, timing, and keyframes, but they do not directly modify the wallpaper renderer or execute generated code.

The first integration should be file-based and provider-neutral:
1. RustWallpaper exports an animation brief and the exact layer IDs/properties available in the current project.
2. The user gives that brief, plus optional reference images, to any AI that can produce structured JSON.
3. The AI returns an `animation.json` proposal.
4. RustWallpaper imports the proposal, validates it, previews it, and lets the user adjust it.
5. The user saves and applies the validated project.

This avoids requiring an API key, a paid AI service, or a particular model. A direct AI API connection can be added later as an optional adapter.

## Phase 8 scope

Phase 8 should build the timeline foundation and the AI hand-off format together:

- A timeline ruler, playhead, duration and FPS controls.
- Play, pause, stop, and loop-mode controls for editor preview.
- Per-layer tracks and keyframe markers.
- Selecting a marker and editing its time, interpolation, and property values.
- Add, update, move, and delete keyframes without creating duplicate timestamps.
- Import/export the versioned animation JSON document.
- An **AI 协作** panel that exports a brief and imports an AI-produced JSON file.
- Validation messages for unknown layer IDs, duplicate tracks, invalid values, unsupported schema versions, and keyframes outside the timeline.

The first version should not attempt to connect to a specific AI provider or generate video. It should make the project portable so the user can work with ChatGPT, other online assistants, or local models.

## Current animation JSON contract

The current Rust model uses:
- `version`: currently `1`.
- `duration_ms`: total duration in milliseconds.
- `fps`: suggested preview/playback frame rate, 1–120.
- `loop_mode`: `once`, `loop`, or `ping_pong`.
- `tracks`: one track per stable layer ID.
- Each keyframe has `time_ms`, `interpolation` (`step`, `linear`, or `ease_in_out`), and optional `values`.
- Supported values are `x`, `y`, `scale`, `opacity`, `rotation_deg`, and `visible`.

Example proposal (the IDs are illustrative; an AI must use the IDs exported by the actual project):

```json
{
  "version": 1,
  "duration_ms": 8000,
  "fps": 30,
  "loop_mode": "loop",
  "tracks": [
    {
      "layer_id": "character",
      "keyframes": [
        {
          "time_ms": 0,
          "interpolation": "ease_in_out",
          "values": { "x": 0.0, "y": 0.0, "scale": 1.0, "opacity": 1.0 }
        },
        {
          "time_ms": 4000,
          "interpolation": "ease_in_out",
          "values": { "x": 0.0, "y": -8.0, "scale": 1.005, "opacity": 1.0 }
        },
        {
          "time_ms": 8000,
          "interpolation": "linear",
          "values": { "x": 0.0, "y": 0.0, "scale": 1.0, "opacity": 1.0 }
        }
      ]
    }
  ]
}
```

The example is a subtle vertical drift only. It is not a claim that the current renderer already plays animation on the desktop. Rotation and more complex deformation must not be advertised as working until the renderer supports them.

## AI hand-off package

The exported collaboration package should contain:
- `animation_brief.md`: canvas size, duration, FPS, loop mode, visual intent, and user constraints.
- `layers.json`: stable layer IDs, human-readable names, source dimensions, base positions, scale, opacity, and visibility. Do not expose absolute local file paths.
- `animation.schema.json` or an equivalent concise schema guide.
- Optional small preview images, only when the user chooses to include them.

The AI should return only a proposed `animation.json` (or a clearly delimited JSON block). It must not invent layer IDs or properties. The application must validate the result before applying it. The original images and existing project files remain unchanged until the user explicitly accepts and saves the proposal.

## Suggested prompt template

> You are helping create a subtle, seamless 2D live-wallpaper animation for RustWallpaper. Use only the layer IDs and properties in the supplied project brief. Return a version-1 RustWallpaper animation JSON document, not code and not a video.
>
> Prefer restrained motion that preserves the original illustration: slow breathing-like scale changes, gentle vertical drift, and small opacity/visibility changes only when they make visual sense. Keep the background stable unless the brief explicitly asks for camera movement. Make the first and last poses match for a seamless loop. Avoid large jumps, fast motion, exaggerated deformation, and unsupported properties.
>
> Use keyframes sparingly. Keep all times within the supplied duration, use the supplied FPS and loop mode, and choose `ease_in_out` for gentle movement. Do not invent layer IDs. If the requested effect cannot be represented by the available properties, explain that limitation instead of fabricating fields.
>
> Return valid JSON matching the supplied RustWallpaper schema. Do not include Markdown fences or commentary in the JSON response.

## Safety and reliability boundaries

- Treat AI output as an untrusted proposal, never as executable code.
- Parse and validate it locally before preview or save.
- Reject unknown layer IDs and unsupported schema versions; show actionable error messages.
- Never send source images or project files to an external AI automatically. The user chooses what to export and which service receives it.
- Never store API keys in the project, animation JSON, or exported collaboration package.
- Preserve the last saved animation if an imported proposal fails validation.
- Provide a manual editing path for every AI-generated keyframe so the user is not dependent on AI.

## Later optional integrations

After the file-based workflow is stable, optional adapters may support OpenAI-compatible APIs, other provider APIs, or local models. Provider configuration must be user-controlled, credentials stored outside project files, and no provider required for core editing or playback.
