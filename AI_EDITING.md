# Regas AI Editing Guide (MCP)

This guide teaches AI agents how to edit, trim, sync, color grade, add effects/transitions, mix audio, and render videos in **Regas** using its built-in **Model Context Protocol (MCP)** server.

Regas also serves this entire guide natively via MCP as resource `regas://guide/ai-editing` and prompt `editing-guide`.

---

## 1. Connecting an AI Client to Regas MCP

Regas ships with a built-in MCP server over stdio JSON-RPC 2.0 — no extra server or Python wrapper required.

### Option A — Live Window Mode (`--live`) (Watch the AI edit live!)
1. Open **Regas**, go to **Options → Regas Mods…**, and enable **AI agents (MCP)** (or click **Copy MCP configuration**).
2. Add this to your MCP client config (Claude Desktop, Cursor, Antigravity, Claude Code, Codex, Windsurf, etc.):

```json
{
  "mcpServers": {
    "regas": {
      "command": "C:\\Path\\To\\Regas.exe",
      "args": ["mcp", "--live"]
    }
  }
}
```

> On Linux/macOS, point `"command"` to `./Regas-linux-x86_64` or `/Applications/Regas.app/Contents/MacOS/regas`.
> In `--live` mode, every edit is an undo step (`Ctrl+Z`), and `save_project`, `render`, `new_project`, and `open_project` ask the user for confirmation inside the window.

### Option B — Headless Mode (Fully autonomous batch editing & rendering)
Runs Regas without a GUI window (great for automated pipelines, batch renders, or unattended edits):

```json
{
  "mcpServers": {
    "regas": {
      "command": "C:\\Path\\To\\Regas.exe",
      "args": ["mcp"]
    }
  }
}
```

In headless mode, start by calling `new_project` or `open_project`, make edits, call `save_project` if you want to keep the `.regas` project file, and call `render` + `render_status` to export video.

---

## 2. Core Mental Model

- **Times are always in seconds** (decimals allowed, e.g. `12.45`), measured from `0.0` at the start of the timeline.
- **Tracks are 0-indexed from top to bottom**:
  - Video tracks composite top-over-bottom (Track `0` covers Track `1`).
  - Audio tracks sum together.
  - Standard layout for clean edits:
    - Track `0` (`video`): Main Footage / Highlights
    - Track `1` (`audio`): Clip Audio / Game SFX (lower gain when music is playing)
    - Track `2` (`audio`): Music / Voiceover
- **Media vs. Events**:
  - `import_media` adds files to the Project Media bin and returns `media` IDs. It does **not** place them on the timeline.
  - `add_event` places a slice of a `media` item onto a track:
    - `at`: timeline start position (seconds)
    - `length`: clip duration on the timeline (seconds)
    - `media_offset`: start time **inside the source media file** (seconds) — use this to skip boring intros and drop straight into the best moment!
    - `video` / `audio`: booleans to place only video or only audio on separate tracks.
- **Every edit tool is one Undo step** (`undo` / `redo`).
- **Always visually verify your work** with `preview_frame` (returns a PNG image directly into your context!) before rendering.

---

## 3. Step-by-Step Editing Workflows

### Workflow A — Beat-Synced Montage (Cut Boring Parts, Keep Only Highlights)

1. **Create & configure the project**:
   ```json
   // new_project
   {"width": 1920, "height": 1080, "frame_rate": 60, "sample_rate": 48000, "resample": "frame_blend", "tempo": 124}
   ```
   - `resample: "frame_blend"` automatically blends all sub-frames in linear light on export whenever source footage has a higher FPS than the project (e.g., 120/144/240/360/480 fps → 60 fps, or 60 → 30 fps) for smooth motion.
2. **Create clean tracks**:
   - `add_track` (`kind: "video", name: "Gameplay"`) → index `0`
   - `add_track` (`kind: "audio", name: "Game SFX"`) → index `1`
   - `add_track` (`kind: "audio", name: "Music"`) → index `2`
3. **Import clips & music**:
   - `import_media` with `paths: ["D:/clips/clip1.mp4", "D:/music/song.m4a"]`.
   - Record the returned `id` and `duration` of each media item.
4. **Inspect footage before cutting** (never cut blindly!):
   - Place the clip temporarily or inspect timestamps using `preview_frame` (`at: 5.0`, `10.0`, `15.0`, …) to identify action highlights vs. boring sections (menus, walking, silence, inventory/looting).
   - Pick exact `[media_offset, duration]` highlight slices.
5. **Place the song & mark beats**:
   - Place the music on Track `2` starting at the best drop/chorus via `media_offset`.
   - Add beat/section markers with `add_marker` (`at`, `name`) so cuts align tightly to the beat.
6. **Place highlight clips with transition overlaps**:
   - **Important**: To apply a transition of length `L` (usually `0.22–0.30s`) between Clip A and Clip B, **overlap Clip B's start by `L` seconds** before Clip A ends!
   - Example (`L = 0.26s`):
     - Clip 1: `at: 0.00, length: 3.00` (ends at `3.00`)
     - Clip 2: `at: 2.74, length: 3.00` (overlaps `2.74..3.00`)
     - Call `set_transition` on Clip 2: `{"event": <clip2_id>, "side": "in", "effect": "org.regas.fx.BlurDissolve", "length": 0.26}`.
   - Also place matching clip audio on Track `1` at low gain (`set_event` with `level: 0.18`, `fade_in: 0.06`, `fade_out: 0.06`) so hit sounds stay audible without overpowering the music.
7. **Keep visuals clean unless the user asks for heavy stylization**:
   - Do **not** blindly stack heavy vignettes, strong sharpen, or camera shakes unless requested — clean source footage + smooth transitions + frame blending looks far better than over-processed clips.
8. **Preview key frames & transitions**:
   - Call `preview_frame` on at least 3–5 moments (intro, a transition midpoint, climax, ending) to confirm framing, brightness, and timing.
9. **Save & render** (see Section 6).

---

### Workflow B — Removing Boring Parts / Dead Air From a Single Video

When trimming one continuous recording (gameplay, tutorial, vlog, stream VOD):

1. Import and place the full recording on Track `0` (video) & Track `1` (audio) at `at: 0.0`.
2. Scan timestamps with `preview_frame` (and check audio peaks if needed) to find dead sections `[t_start, t_end]`.
3. **Cut from right-to-left (latest timestamps first)** OR re-query `list_events` after each ripple delete so timestamps never shift underneath you:
   - `split_event` at `t_start`
   - `split_event` at `t_end`
   - `list_events` to find the middle event ID between `t_start` and `t_end`
   - `delete_events` with `{"events": [<id>], "ripple": true}` — automatically closes the gap!
4. Add tiny audio crossfades (`fade_in: 0.04, fade_out: 0.04`) on remaining audio events to prevent clicks at cut points.

---

### Workflow C — Applying GPU Video FX, Color Grading & Keyframes

1. **Discover effects**: call `list_available_effects` with `kind: "video"` (or `"transition"`, `"audio"`, `"generator"`) and optional `search`.
2. **Add an effect** to an event, track, media, or master video output:
   - Event-only FX: `add_effect({"event": <id>, "effect": "<effect_id>"})`
   - Whole-track FX: `add_effect({"track": 0, "effect": "<effect_id>"})`
3. **Inspect its exact parameter names & ranges**:
   - Call `get_effect({"track": 0, "index": 0})` — NEVER guess parameter names!
4. **Set static or keyframed values**:
   - Static value: `set_effect({"track": 0, "index": 0, "values": {"amount": 25.0}})`
   - Keyframe animation: pass `"at"` (seconds) and `"curve"` (`"linear"`, `"smooth"`, `"fast"`, `"slow"`, `"sharp"`, `"hold"`):
     ```json
     {"event": 12, "index": 0, "at": 0.0, "curve": "smooth", "values": {"amount": 0.0}}
     {"event": 12, "index": 0, "at": 0.4, "curve": "smooth", "values": {"amount": 40.0}}
     ```
5. **Verify visually** with `preview_frame` so effects are subtle and never blow out highlights or crush shadows.

---

### Workflow D — Audio Mixing, Fades & Voiceover Ducking

- **Track volume guidelines**:
  - Voiceover / main dialogue: `level: 1.0` (0 dB)
  - Background music under voice: `level: 0.20–0.30` (-14 to -10 dB)
  - Background music (montage lead): `level: 0.92–0.98`
  - Game SFX under montage music: `level: 0.15–0.25`
- **Smooth fades**: always put `fade_in` (`0.15–0.30s`) at video start and `fade_out` (`0.40–1.00s`) at video end on the music event via `set_event`.
- **Dynamic ducking**: use `set_envelope` on the music track (`kind: "volume"`) to smoothly dip music volume down during speech and raise it back up afterward.

---

### Workflow E — Lyric-Synced Neon Gaming Montage (1-Call High-Level Tools)

Use Regas's dedicated montage MCP tools to build glowing kinetic-lyric & PiP chorus-drop montages in just a few deterministic calls (all single-step undoable):

1. **Detect exact BPM & beat timestamps automatically**:
   ```json
   // detect_beats
   {"media": 2, "sensitivity": 0.55, "add_markers": true}
   ```
   Returns exact `bpm` and `beats` array in seconds, and places timeline markers so you never have to guess beat timings.
2. **Apply a cohesive Neon Look + Frame Blending**:
   ```json
   // apply_montage_look
   {"track": 0, "look": "neon_magenta"}
   ```
   Supports `"neon_magenta"`, `"cyber_cyan"`, `"ultraviolet"`, and `"clean_high_fps"`, and automatically enables linear-light `frame_blend` for smooth 240/360fps → 60fps motion blur.
3. **Drop keyframed beat hits on cuts** (`zoom_blur`, `kaleidoscope`, `neon_flash`, `camera_shake`, `velocity_ramp`):
   ```json
   // add_beat_impact
   {"events": [14, 18, 22], "style": "zoom_blur", "intensity": 1.0}
   ```
4. **Create a framed PiP Chorus Drop over an animated cosmic backdrop**:
   ```json
   // add_pip_chorus_drop
   {"start": 47.0, "end": 62.0, "theme": "neon_magenta", "scale": 0.72, "entry_impact": "kaleidoscope"}
   ```
   Automatically splits the gameplay clip at `start`/`end`, animates smooth `PictureInPicture` shrink & expand back to fullscreen, adds subtle vignette framing, and creates an animated `NightSky` + `BokehLights` cosmic particle backdrop track right underneath!
5. **Generate a glowing Kinetic / Karaoke Lyric track**:
   ```json
   // add_lyric_sequence
   {
     "style": "karaoke",
     "theme": "neon_magenta",
     "font": "Press Start 2P",
     "size": 36,
     "y": 0.22,
     "lines": [
       {"start": 47.2, "end": 49.0, "text": "Too hot for you to leave her"},
       {"start": 49.0, "end": 50.6, "text": "Who's that Chick?"}
     ]
   }
   ```
   Also accepts `"lrc": "[0:47.20] Too hot for you to leave her\n[0:49.00] Who's that Chick?"` and styles `"karaoke"` (word-by-word highlight), `"chorus_pop"` (tilted pop-in snaps), and `"stretched_glow"` (wide vocal hits with zoom-blur bloom). Automatically stacks tuned `SuperGlow` + `Aberration` on the top `Lyrics` track!

---

## 4. Curated Built-In FX & Transitions Cheat Sheet

Call `list_available_effects` to see all 550+ installed FX (including any OpenFX / Sapphire / VST3 plugins on the machine). Reliable built-in IDs that work out of the box on every Regas install:

### Smooth Transitions (`set_transition`)
| Effect ID | Best Use |
| --- | --- |
| `org.regas.fx.BlurDissolve` | Clean, smooth motion-blurred crossfade (great default) |
| `org.regas.fx.DefocusDissolve` | Soft lens-defocus transition |
| `org.regas.fx.CrossDissolve` | Eased classic dissolve |
| `org.regas.fx.AberrationDissolve` | RGB chromatic-split hype transition |
| `org.regas.fx.ElasticWhip` | Fast directional whip-pan transition |
| `org.regas.fx.WhipPan` | Smooth horizontal whip pan |
| `org.regas.fx.ZoomPunch` | Punchy zoom-in cut for beat drops |
| `org.regas.fx.ZoomThrough` | Smooth zoom-through cut |
| `org.regas.fx.GlowDissolve` | Bright glow bloom cut for climaxes |
| `org.regas.fx.ExposureDissolve` | Clean film exposure flash cut |
| `org.regas.Dissolve` | Simple linear crossfade |

### Video FX (`add_effect`)
| Effect ID | Best Use |
| --- | --- |
| `org.regas.ColorGrading` | Full color wheels, LUTs & exposure grading |
| `org.regas.BrightnessContrast` | Quick brightness & contrast tweak |
| `org.regas.fx.HueSaturation` | Vibrance / saturation boost |
| `org.regas.fx.Glow` | Soft highlight bloom |
| `org.regas.fx.AuraGlow` | Stylized aura glow |
| `org.regas.fx.Sharpen` | Detail sharpen (keep `amount` modest, e.g. 20–35; default 80 is strong) |
| `org.regas.fx.LensVignette` | Corner vignette (only add when requested; keep `amount` subtle, 20–40) |
| `org.regas.fx.Aberration` | Chromatic aberration accent |
| `org.regas.fx.CameraShake` | Camera shake (only use if explicitly requested) |
| `org.regas.GaussianBlur` | Background blur |
| `org.regas.RadialBlur` | Radial zoom blur |

---

## 5. Rendering & Exporting

1. Call `list_render_templates` to check which hardware encoders (`ready: true`) are available on this PC.
2. Preferred templates (pick `nvenc` / `qsv` / `videotoolbox` when `ready: true`, otherwise `cpu`):
   - **1080p 60 fps (NVIDIA GPU)**: `avc:1920x1080:60-1:nvenc`
   - **1080p 60 fps (CPU fallback)**: `avc:1920x1080:60-1:cpu`
   - **1440p 60 fps (NVIDIA GPU)**: `hevc:2560x1440:60-1:nvenc`
   - **4K 2160p 60 fps (NVIDIA GPU)**: `hevc:3840x2160:60-1:nvenc`
   - **4K 2160p 60 fps 10-bit (NVIDIA GPU)**: `hevc10:3840x2160:60-1:nvenc`
3. Start the render:
   ```json
   // render
   {"path": "D:/Exports/final.mp4", "template": "avc:1920x1080:60-1:nvenc", "overwrite": true}
   ```
   - Optional `"from"` and `"to"` (seconds) render just a test range first!
4. Poll `render_status` until `"state": "done"` (or `"failed"`).

---

## 6. Tool Quick Reference

| Category | Tools |
| --- | --- |
| **Project** | `project_info`, `new_project`, `open_project`, `save_project`, `set_project_settings` |
| **Media** | `import_media`, `list_media`, `remove_media` |
| **Tracks** | `list_tracks`, `add_track`, `delete_track`, `set_track` |
| **Events** | `list_events`, `add_event`, `move_event`, `trim_event`, `split_event`, `delete_events`, `set_event`, `group_events` |
| **Markers & Envelopes** | `list_markers`, `add_marker`, `add_region`, `delete_marker`, `list_envelopes`, `set_envelope` |
| **Navigation & Window** | `set_cursor`, `select_events`, `set_loop_region`, `list_commands`, `run_command` *(live only)* |
| **FX & Transitions** | `list_available_effects`, `list_effects`, `add_effect`, `remove_effect`, `get_effect`, `set_effect`, `set_transition` |
| **Montage & Lyrics** | `detect_beats`, `add_lyric_sequence`, `add_pip_chorus_drop`, `add_beat_impact`, `apply_montage_look` |
| **Generators** | `add_generated_media`, `get_generated_media`, `set_generated_media` |
| **Preview & Render** | `preview_frame`, `export_frame`, `list_render_templates`, `render`, `render_status`, `cancel_render` |
| **History & Raw Model** | `undo`, `redo`, `project_json`, `patch_project` |

---

## 7. Common Pitfalls & Pro Tips

- **Transitions need overlapping clips**: if Clip B starts right where Clip A ends (`gap = 0`), a transition has nothing to dissolve from. Overlap Clip B by `0.25–0.30s` before calling `set_transition`.
- **High-FPS clips looking choppy at 60 fps**: make sure `resample` is `"frame_blend"` in `set_project_settings` — Regas automatically averages all sub-frames in linear light on export.
- **Avoid unrequested heavy defaults**: `LensVignette` defaults to `amount: 70` and `Sharpen` defaults to `amount: 80`. Always check with `get_effect` and dial them down, or leave raw clips clean when appropriate.
- **Inspect with `preview_frame`**: never guess whether a cut, transition, or grade looks good — inspect frames directly before starting a full render.
- **Anything not covered by a dedicated tool** (like custom Video Bus settings, Pan/Crop keyframes, or track composite modes) can be read with `project_json` (RFC 6901 pointer) and edited safely with `patch_project` (RFC 6902 patch, validated before applying).
