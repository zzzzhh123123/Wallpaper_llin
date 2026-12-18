# Open AI collaboration and manual animation workflow

## Product intent

RustWallpaper must support three equally valid creation paths:

1. **Manual only:** the user creates and edits every keyframe inside RustWallpaper. No AI, account, network connection, API key, or paid service is needed.
2. **Copy-and-paste AI collaboration:** the user opens any AI product independently (ChatGPT, Claude, Gemini, GLM, a local model, or another assistant), copies a task brief from RustWallpaper, asks that AI to create a reusable animation proposal, then pastes or imports the result back into RustWallpaper. RustWallpaper does not call that AI.
3. **File-based collaboration:** the user exports a portable project brief and layer manifest, gives selected files to an AI or another person, and imports the returned animation file.

These paths must use the same documented animation format so that AI-created work remains editable by hand and can be shared with other users. The application must not depend on a particular AI provider.

## Explicit non-goals for the first implementation

- No built-in AI API calls, API-key settings, provider login, or model billing.
- No automatic upload of source images, project files, or personal data.
- No requirement that a user has an AI account.
- No generated executable code or scripts from AI.
- No claim that a JSON animation can create new image detail, independently animate parts of a flattened character, or produce a video by itself.

## Recommended user experience

### A. Create manually

The user can add, move, edit, and delete keyframes in the timeline. Each operation is available without opening the AI panel. The same animation document is saved whether it was made manually or imported from an AI.

### B. Ask any AI using copy and paste

The AI collaboration panel should provide:
- **复制项目说明** — copies canvas dimensions, duration, FPS, loop mode, visual goal, and constraints.
- **复制图层清单** — copies stable layer IDs, names, supported properties, and base transforms. Do not include absolute file paths.
- **复制完整 AI 任务** — combines the project brief, layer list, schema rules, and a reusable prompt into one clipboard-ready text.
- **粘贴 AI 结果** — accepts JSON copied from any AI. It should tolerate a surrounding Markdown code fence, but validate the extracted JSON strictly.
- **导入 JSON 文件** — imports a saved result when the AI provides a file rather than text.
- **预览 / 对比 / 接受 / 拒绝** — preview the proposed changes before applying them. Never silently replace the current animation.

The user independently chooses which AI service to open and what information or reference images to share. The app only copies text to the clipboard or saves files locally; it does not contact the AI service.

### C. Share work with another person

An animation should be shareable as a portable `animation.json` file, with a small README describing the canvas assumptions and required layer IDs. A recipient can import it into a project with matching layer IDs, inspect it, edit it, and save a new copy. If IDs do not match, show a layer-mapping screen rather than silently applying tracks to the wrong image.

## Phase 8 timeline scope

- Timeline ruler, playhead, duration and FPS controls.
- Play, pause, stop, and loop-mode controls for editor preview.
- Per-layer tracks and keyframe markers.
- Select a marker and edit its time, interpolation, and property values.
- Add, update, move, duplicate, and delete keyframes.
- Prevent duplicate timestamps on the same track, or present a clear merge/replace choice.
- Import/export the versioned animation JSON document.
- AI collaboration panel with copy buttons and paste/import actions.
- Validate unknown layer IDs, duplicate tracks, invalid values, unsupported schema versions, and keyframes outside the timeline.
- Preserve the current animation until the user explicitly accepts an imported proposal.

## Current animation JSON contract

The current Rust model uses:
- `version`: currently `1`.
- `duration_ms`: total duration in milliseconds.
- `fps`: suggested preview/playback frame rate, 1–120.
- `loop_mode`: `once`, `loop`, or `ping_pong`.
- `tracks`: one track per stable layer ID.
- Each keyframe has `time_ms`, `interpolation` (`step`, `linear`, or `ease_in_out`), and optional `values`.
- Supported values are `x`, `y`, `scale`, `opacity`, `rotation_deg`, and `visible`.

Example (IDs are illustrative; an AI must use IDs copied from the actual project):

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

This example only describes subtle whole-layer vertical drift and scale. It does not imply that desktop GPU playback, rotation, mesh deformation, eye blinking, or hair simulation is already implemented. Those require separate renderer or asset capabilities.

## Copy-ready AI prompt template

The app should generate a prompt populated with the real project data. The following is the generic base:

> You are helping create an editable 2D live-wallpaper animation for RustWallpaper. Do not write code and do not call any API. Use only the layer IDs and properties in the project brief below.
>
> Create a restrained, seamless loop that preserves the original artwork. Keep the background stable unless camera movement is explicitly requested. Use a small number of keyframes and smooth `ease_in_out` interpolation for gentle motion. Make the first and last poses match where a seamless loop is requested.
>
> Return one valid RustWallpaper version-1 animation JSON document. Keep all keyframe times within the specified duration. Do not invent layer IDs, unsupported properties, or image layers. If an effect cannot be represented by the available properties (for example, independently moving hair or blinking eyes on a single flattened character image), explain the limitation and do not fake it with unrelated transforms.
>
> Return the JSON only. The user will review, preview, and edit it before accepting it.

## Layer IDs and portability

- Every layer needs a stable, unique ID that survives save/reopen and project export/import.
- Display names may change; IDs must not change just because a user renames a layer.
- The portable manifest may include IDs, names, source dimensions, canvas-relative transform, opacity, visibility, and supported capabilities.
- Do not export absolute local paths, usernames, or machine-specific directories.
- On import into a different project, compare IDs and show explicit mapping for unmatched layers.
- A shareable animation is a proposal for matching layer IDs and coordinate conventions, not a self-contained copy of copyrighted/source artwork.

## Asset limitations and future AI-assisted preparation

A single flattened character image can be moved, scaled, rotated, and faded as one layer. It cannot independently animate eyes, hair, clothing, or limbs without separated assets, masks, or a mesh/rig system. RustWallpaper may later offer an optional workflow for users to manually split assets or use an external AI/image editor to prepare separate transparent PNG layers. The user must review those assets before import. No automatic external upload is allowed.

## Validation and reliability

- Treat AI output as untrusted data, never executable code.
- Parse and validate locally before preview or save.
- Reject unsupported schema versions and invalid numeric values with actionable messages.
- Never run scripts returned by an AI.
- Never overwrite the last saved animation when an import fails.
- Keep manual controls available for every supported property.
- The app remains fully usable offline without AI.

## Future optional integrations

Direct provider APIs are outside the initial design. If ever considered later, they must be strictly optional and must not replace the copy/paste and manual workflows.
