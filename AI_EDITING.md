# Regas AI Editing Guide (MCP)

This guide teaches AI agents how to edit, trim, sync, color grade, animate, add effects/transitions, mix audio, and render videos in **Regas** using its built-in **Model Context Protocol (MCP)** server.

Regas serves this guide natively via MCP as resource `regas://guide/ai-editing` and prompt `editing-guide` (alongside `regas://guide/quickstart`, `regas://project/summary`, and `regas://effects/catalog`).

---

## 1. Connecting an AI Client to Regas MCP

Regas ships with a built-in MCP server over stdio JSON-RPC 2.0 — no extra server or wrapper required.

### Option A — Live Window Mode (`--live`) (Watch the AI edit live!)
1. Open **Regas**, go to **Options → Regas Mods…**, and enable **AI agents (MCP)** (or click **Copy MCP configuration**).
2. Add this to your MCP client config:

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
> In `--live` mode, every edit is an undo step (`Ctrl+Z`), and `save_project`, `render`, `render_wait`, `new_project`, and `open_project` ask the user for confirmation inside the window.

### Option B — Headless Mode (Fully autonomous batch editing & rendering)
Runs Regas without a GUI window (ideal for automated pipelines, batch renders, or unattended edits):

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

In headless mode, start by calling `new_project` or `open_project`, make edits, call `save_project` if you want to keep the `.regas` file, and call `render_wait` (or `render` + `render_status`) to export video.

---

## 2. Core Mental Model

- **Times are always in seconds** (decimals allowed, e.g. `12.45`), measured from `0.0` at the start of the timeline.
- **Tracks are 0-indexed from top to bottom**:
  - Video tracks composite top-over-bottom (Track `0` covers Track `1`).
  - Audio tracks sum together.
- **Media vs. Events**:
  - `probe_media` inspects any file on disk **without** importing it.
  - `import_media` adds files to Project Media and returns `media` IDs (does not place them on the timeline).
  - `add_event` places a slice of a `media` item onto a track (`at`, `length`, `media_offset`, `video`, `audio`).
- **Atomic Undo & `batch`**:
  - Every edit tool is 1 undo step. Wrap multi-step sequences in `batch` so they commit as **one atomic undo step** with automatic rollback on error!
- **Visual & Technical QA**:
  - Inspect raw footage before cutting with `preview_media_frame` or a contact sheet via `preview_strip`.
  - Inspect timeline moments with `preview_frame` / `preview_strip`, and run `diagnose_project` before export to catch offline media, black gaps, micro-slivers, high-FPS resample issues, and chapter warnings.

---

## 3. Cookbook 1 — Documentary / Storytelling Style

Clean, retention-focused YouTube storytelling (white studio title cards, inline color-highlighted keywords, dark void reveals, framed gameplay insets, 3D Polaroid evidence shelves, punch-in callouts, tight jump-cut voiceover, `-14 LUFS` audio polish).

### Step 1: Project Setup & Source Inspection
1. Create a 1080p60 (or 4K60) project:
   ```json
   // new_project
   {"width": 1920, "height": 1080, "frame_rate": 60, "sample_rate": 48000, "resample": "frame_blend"}
   ```
   *(Switch later anytime with `switch_aspect_preset`: `"1080p60"`, `"4k60"`, `"shorts_9_16"`, `"square_1_1"`.)*
2. Probe & import voiceover, gameplay B-roll, screenshots, and background music (`probe_media` → `import_media`).
3. Check available clean sans-serif fonts with `list_fonts` (e.g. `"Segoe UI"`, `"Montserrat"`, `"Inter"`, `"Arial"`).

### Step 2: Clean Voiceover Jump Cuts, Vocal Polish & Auto-Ducking
1. Place voiceover on Track `1` (Audio) and background music on Track `2` (Audio).
2. Strip dead air automatically in 1 atomic undo step:
   ```json
   // remove_silence
   {"track": 1, "threshold_db": -34.0, "min_silence_ms": 420, "padding_ms": 80, "ripple": true, "grouped": true}
   ```
   *(Preview ranges first with `detect_silence` if you want to inspect before cutting.)*
3. Polish the voice track with Regas's 4-stage broadcast chain (80Hz HPF → Vocal Compressor → 3-Band Presence EQ → Limiter):
   ```json
   // apply_voice_polish
   {"track": 1}
   ```
4. Duck background music automatically whenever the narrator speaks:
   ```json
   // configure_ducking
   {"controller_track": 1, "listener_tracks": [2], "floor_db": -14.0, "peak": 0.2}
   ```

### Step 3: Studio Stage Cards & Inline Color/Pill Highlights
Use `add_story_card` to build crisp documentary narrative beats with inline `{color:word}` and `{pill:color:BADGE}` markup:
- **White Studio Stage (soft vignetted paper + charcoal text + vivid inline keywords)**:
  ```json
  // add_story_card
  {
    "text": "he just has {red:one} problem.",
    "stage": "white_studio",
    "start": 0.0,
    "end": 3.2,
    "animation": "typewriter_fade",
    "font": "Segoe UI",
    "size": 42
  }
  ```
- **White Studio + Framed Gameplay Inset (caption above, framed clip with Drop Shadow below)**:
  ```json
  // add_story_card
  {
    "text": "he runs on {crimson:962} lines of {pill:gold:CODE}",
    "stage": "white_studio",
    "start": 3.2,
    "end": 7.5,
    "animation": "typewriter_fade",
    "inset_media": 4,
    "inset_scale": 0.56,
    "iris_wipe_in": true
  }
  ```
- **Dark Void Dramatic Reveal (`recede_fade`) or Gameplay Overlay (`overlay`)**:
  ```json
  // add_story_card
  {
    "text": "until {green:500} stars changed everything.",
    "stage": "dark_void",
    "start": 7.5,
    "end": 10.8,
    "animation": "recede_fade"
  }
  ```
  Supported inline markup tags: `red`, `crimson`, `pink`, `green`, `emerald`, `lime`, `cyan`, `blue`, `gold`, `yellow`, `orange`, `purple`, `white`, `gray`, `#RRGGBB`, `#RRGGBBAA`, and pill badges `{pill:gold:HUGE}` / `{pill:#E62229:ALERT}`.

### Step 4: 3D Polaroid Card & 3-Card Perspective Shelf
Showcase screenshots, clips, or evidence floating in 3D space over a Dark Void backdrop with gentle yaw/roll drift:
```json
// add_polaroid_showcase
{
  "media": [5, 6, 7],
  "start": 11.0,
  "end": 16.0,
  "layout": "shelf_3d",
  "top_caption": "the {red:three} turning points",
  "bottom_caption": "{gold:2026} archive",
  "font": "Segoe UI"
}
```
Use `"layout": "hero"` for a single large gently-tilted Polaroid card.

### Step 5: Punch-In Zoom Callouts & Subtitles
- Draw viewer focus to a UI element, chat line, or detail on any video event:
  ```json
  // add_punch_zoom
  {"event": 18, "start": 21.0, "end": 23.8, "zoom": 2.1, "x": 0.35, "y": -0.25, "ease": 0.28}
  ```
- Import timed `.srt` / `.vtt` captions onto a clean top track via `import_subtitles`, or export them with `export_subtitles`.

### Step 6: Loudness, Chapters, QA & Export
1. Add chapter markers (`add_marker`) and validate YouTube's rules with `youtube_chapters`.
2. Normalize the full mix to YouTube's exact `-14 LUFS` target + safety limiter:
   ```json
   // normalize_loudness
   {"target_lufs": -14.0, "add_limiter": true}
   ```
3. Run `preview_strip` across key timestamps + `diagnose_project`, then export with `render_wait`.

---

## 4. Cookbook 2 — After Effects-Style Hyper-Edit Montage

High-energy, frame-blended gaming/music montages with exact BPM beat detection, glowing kinetic lyrics (`WaveBounce`, `ArcScatter`, `WideGhost`, accent-colored `Karaoke`), tilted/curved floating PiP chorus drops over `AcidBokeh` or `WarpStreaks`, mirrored `TileWhip` & `ZoomPunch` transitions, mid-clip hits, and up to `+1000%` velocity ramps.

### Step 1: High-FPS Frame-Blended Timeline & Beat Detection
1. Create a 60 fps project with linear-light `frame_blend` (smoothly averages 120/240/360/480 fps gameplay sub-frames on export):
   ```json
   // new_project
   {"width": 1920, "height": 1080, "frame_rate": 60, "sample_rate": 48000, "resample": "frame_blend"}
   ```
2. Import your song and gameplay clips (`import_media`).
3. Detect exact BPM, place beat markers, and sync the project's musical tempo grid in 1 call:
   ```json
   // detect_beats
   {"media": 2, "sensitivity": 0.55, "add_markers": true, "set_tempo": true}
   ```
   *(Use `analyze_audio_peaks` on the music media to find the exact chorus drop / loudest peak timestamp, and `detect_scenes` or `preview_strip` to pick highlight moments from raw gameplay.)*

### Step 2: Beat-Synced Cuts & Mirrored Whip / Punch Transitions
1. Place highlight clips on Track `0` (Gameplay) and optional low-gain game SFX on Track `1` (`level: 0.18`), or snap placed clips cleanly onto your beat markers with `beat_sync_clips`.
2. Connect clips with fast, overlapping transitions using `insert_transition_between` (automatically overlaps `event_b` onto `event_a` and ripples downstream clips!):
   ```json
   // insert_transition_between
   {"event_a": 10, "event_b": 11, "effect": "org.regas.fx.TileWhip", "length": 0.24, "ripple": true}
   ```
   Great montage transitions: `org.regas.fx.TileWhip`, `org.regas.fx.ZoomPunch`, `org.regas.fx.ElasticWhip`, `org.regas.fx.AberrationDissolve`, `org.regas.fx.GlowDissolve`, `org.regas.fx.BlurDissolve`.

### Step 3: Cohesive Neon / Acid / Ember Color Look
Apply a cohesive look + guaranteed `frame_blend` resampling (automatically replaces any prior look pass cleanly so you can experiment freely):
```json
// apply_montage_look
{"track": 0, "look": "ember_orange"}
```
Available looks: `"neon_magenta"`, `"cyber_cyan"`, `"ultraviolet"`, `"ember_orange"`, `"toxic_lime"`, `"clean_high_fps"`.

### Step 4: Beat Impact Hits & +1000% Velocity Ramps (Clip Start or Mid-Clip!)
Hit cut starts OR exact mid-clip beat timestamps (`"at"`):
```json
// Mid-clip Tile Whip kick
{"event": 14, "style": "tile_whip", "intensity": 1.2, "at": 18.45}

// +450% to +850% Velocity Ramp spike into slow-mo dip (uses -100%..+1000% Velocity envelope)
{"event": 15, "style": "velocity_ramp", "intensity": 1.4, "at": 21.10}

// Ember letterbox pulse on chorus build
{"event": 16, "style": "ember_letterbox", "intensity": 1.0}
```
All `add_beat_impact` styles: `"zoom_blur"`, `"kaleidoscope"`, `"neon_flash"`, `"camera_shake"`, `"velocity_ramp"`, `"tile_whip"`, `"ember_letterbox"`.

### Step 5: Tilted / Curved PiP Chorus Drop Over Acid Bokeh or Warp Streaks
Float gameplay in a tilted, subtly curved, drop-shadowed frame over an animated neon backdrop during the chorus:
```json
// add_pip_chorus_drop
{
  "start": 32.0,
  "end": 44.0,
  "theme": "toxic_lime",
  "backdrop": "acid_bokeh",
  "scale": 0.72,
  "tilt_deg": -8.0,
  "curve_warp": true,
  "drop_shadow": true,
  "entry_impact": "tile_whip"
}
```
Backdrops: `"cosmic_stars"`, `"acid_bokeh"`, `"warp_streaks"`. Themes: `"neon_magenta"`, `"cyber_cyan"`, `"ultraviolet"`, `"gold_ember"`, `"ember_orange"`, `"toxic_lime"`.

### Step 6: Glowing Kinetic Lyrics (`wave_bounce`, `arc_scatter`, `wide_ghost`, `karaoke`)
```json
// add_lyric_sequence
{
  "style": "wave_bounce",
  "theme": "ember_orange",
  "font": "Impact",
  "size": 38,
  "y": 0.22,
  "lrc": "[0:32.00] Light up the night\n[0:34.10] Never slow down"
}
```
Styles:
- `"karaoke"`: Crisp white phrase with active word highlighted in vivid theme accent color + rounded pill badge.
- `"wave_bounce"`: `_Wave_Bounce` kinetic stagger + `SuperGlow` + `DropShadow` + `Aberration`.
- `"arc_scatter"`: `_Arc_Scatter` curved dispersion + dual-tone `SuperGlow`.
- `"wide_ghost"`: Wide-tracked uppercase `_Wide_Echo_Pulse` main layer + translucent offset ghost echo track underneath.
- `"chorus_pop"`: Alternating tilted scale-snap callouts.
- `"stretched_glow"`: Wide vocal hits with zoom-blur bloom entry.

### Step 7: Custom Keyframe Polish, QA & Export
- Fine-tune any FX with `get_effect` → `set_effect` (supports batch `keyframes` with Bézier handles!) or 3D camera moves via `set_track_motion`.
- Add subtle Video Bus motion blur if desired via `set_video_bus`.
- Visually verify beats & transitions with `preview_strip`, run `diagnose_project`, and export with `render_wait`.

---

## 5. Curated Built-In FX, Generators & Transitions Cheat Sheet

Call `list_available_effects` to search all 550+ installed FX (including OpenFX / VST3 plugins), and `list_effect_presets` + `apply_effect_preset` to browse and apply factory presets.

### Transitions (`insert_transition_between` / `set_transition`)
| Effect ID | Best Use |
| --- | --- |
| `org.regas.fx.TileWhip` | Mirrored-tile directional motion-blur whip with RGB spread & optional cinema bars |
| `org.regas.fx.ZoomPunch` | Punchy zoom-in cut for beat drops |
| `org.regas.fx.ZoomThrough` | Smooth zoom-through cut |
| `org.regas.fx.ElasticWhip` | Fast elastic directional whip pan |
| `org.regas.fx.WhipPan` | Clean horizontal whip pan |
| `org.regas.fx.BlurDissolve` | Smooth motion-blurred crossfade (great clean default) |
| `org.regas.fx.DefocusDissolve` | Soft lens-defocus transition |
| `org.regas.fx.AberrationDissolve` | RGB chromatic-split hype transition |
| `org.regas.fx.GlowDissolve` | Bright glow bloom cut for climaxes |
| `org.regas.fx.ExposureDissolve` | Film exposure flash cut |
| `org.regas.fx.PolygonWipe` | Geometric hexagon/octagon iris portal wipe |
| `org.regas.fx.CrossDissolve` | Eased classic dissolve |

### Video FX (`add_effect`)
| Effect ID | Best Use |
| --- | --- |
| `org.regas.fx.PolaroidFrame` | Floating 3D Polaroid photo card with yaw/pitch/roll & drop shadow |
| `org.regas.fx.DropShadow` | Soft shadow behind transparent titles or PiP frames |
| `org.regas.fx.SuperGlow` | Multi-band neon glow (near/middle/far tintable bands) |
| `org.regas.fx.Aberration` | Radial/directional RGB chromatic aberration |
| `org.regas.fx.DirectionalBlur` | Fast directional motion smear (supports mirrored edges) |
| `org.regas.fx.Transform` | 2D position/scale/turn/skew with mirrored edge tiling |
| `org.regas.fx.Fisheye` | Curved-screen / wide-lens bulge |
| `org.regas.fx.ZoomSpinBlur` | Radial zoom + spin blur beat impact |
| `org.regas.fx.Kaleidoscope` | Mirrored kaleidoscope drop flash |
| `org.regas.fx.CameraShake` | Procedural handheld / impact camera shake |
| `org.regas.fx.HueSaturation` | Saturation, vibrance & tint grading |
| `org.regas.fx.LensVignette` | Soft edge vignette (keep `amount` modest, 20–35) |
| `org.regas.ColorGrading` | Full color wheels, LUTs & exposure grading |
| `org.regas.PictureInPicture` | Keyframeable floating PiP framing |
| `org.regas.Crop` | Clean letterbox / edge crop |

### Generators (`add_generated_media`)
| Generator ID | Best Use |
| --- | --- |
| `org.regas.TitlesText` | Rich inline-colored text (`color=#RRGGBB`, `bg=#RRGGBBAA`), rounded pills, & 56 kinetic animations (`_Wave_Bounce`, `_Arc_Scatter`, `_Typewriter_Fade`, `_Recede_Fade`, `_Wide_Echo_Pulse`, `_Popup`) |
| `org.regas.fx.AcidBokeh` | Glowing neon bokeh orbs drifting over dark space |
| `org.regas.fx.WarpStreaks` | High-speed dual-color neon warp streak lines |
| `org.regas.fx.NightSky` | Animated starry sky & milky way backdrop |
| `org.regas.SolidColor` | Clean studio paper / dark void color stage |

---

## 6. Rendering & Exporting

1. Call `list_render_templates` to see available hardware encoders (`ready: true`).
2. Preferred templates (pick `nvenc` / `qsv` / `videotoolbox` when `ready: true`, otherwise `cpu`):
   - **1080p 60 fps (NVIDIA GPU)**: `avc:1920x1080:60-1:nvenc`
   - **1080p 60 fps (CPU fallback)**: `avc:1920x1080:60-1:cpu`
   - **1440p 60 fps (NVIDIA GPU)**: `hevc:2560x1440:60-1:nvenc`
   - **4K 2160p 60 fps (NVIDIA GPU)**: `hevc:3840x2160:60-1:nvenc`
   - **4K 2160p 60 fps 10-bit (NVIDIA GPU)**: `hevc10:3840x2160:60-1:nvenc`
3. Export synchronously with `render_wait` (or asynchronously with `render` + `render_status` / `cancel_render`):
   ```json
   // render_wait
   {"path": "D:/Exports/final.mp4", "template": "avc:1920x1080:60-1:nvenc", "overwrite": true}
   ```
   Optional `"from"` and `"to"` (seconds) render a quick test slice first.

---

## 7. Complete MCP Tool Quick Reference

| Category | Tools |
| --- | --- |
| **Project & Media** | `project_info`, `new_project`, `open_project`, `save_project`, `set_project_settings`, `switch_aspect_preset`, `probe_media`, `import_media`, `list_media`, `remove_media` |
| **Analysis & QA** | `detect_beats`, `detect_silence`, `detect_scenes`, `analyze_audio_peaks`, `measure_loudness`, `diagnose_project`, `list_fonts` |
| **Tracks & Events** | `list_tracks`, `add_track`, `delete_track`, `set_track`, `list_events`, `add_event`, `move_event`, `trim_event`, `split_event`, `delete_events`, `set_event`, `group_events`, `duplicate_event`, `close_gaps`, `copy_effects` |
| **Transitions, FX & Presets** | `list_available_effects`, `list_effects`, `add_effect`, `remove_effect`, `get_effect`, `set_effect` *(supports batch Bézier `keyframes`)*, `set_transition`, `insert_transition_between`, `list_effect_presets`, `apply_effect_preset`, `set_video_bus` |
| **Framing & 3D Motion** | `get_pan_crop`, `set_pan_crop`, `get_track_motion`, `set_track_motion`, `add_punch_zoom` |
| **Storytelling & AE Montage** | `add_story_card`, `add_polaroid_showcase`, `add_lyric_sequence`, `add_pip_chorus_drop`, `add_beat_impact`, `apply_montage_look`, `beat_sync_clips` |
| **Audio, Captions & YouTube** | `remove_silence`, `apply_voice_polish`, `configure_ducking`, `normalize_loudness`, `import_subtitles`, `export_subtitles`, `youtube_chapters` |
| **Markers, Envelopes & Generators** | `list_markers`, `add_marker`, `add_region`, `delete_marker`, `list_envelopes`, `set_envelope`, `add_generated_media`, `get_generated_media`, `set_generated_media` |
| **Preview & Render** | `preview_frame`, `preview_media_frame`, `preview_strip`, `export_frame`, `list_render_templates`, `render`, `render_wait`, `render_status`, `cancel_render` |
| **Transactions, Window & Raw Model** | `batch`, `undo`, `redo`, `history_info`, `set_cursor`, `select_events`, `set_loop_region`, `play`, `stop`, `list_commands`, `run_command` *(live only)*, `project_json`, `patch_project` |

---

## 8. Common Pitfalls & Pro Tips

- **Use `insert_transition_between` instead of manual overlaps**: it automatically overlaps `event_b` onto `event_a`, ripples later clips, and applies the transition in 1 undo step.
- **Always use `batch` for multi-step edits**: if step 5 of 8 fails, steps 1–4 roll back cleanly and your edit stays 1 undo step in `--live` mode.
- **High-FPS clips looking choppy at 60 fps**: set `resample: "frame_blend"` in `new_project` / `set_project_settings` (or via `apply_montage_look`).
- **Never guess effect parameter names or font names**: inspect with `get_effect` / `list_effect_presets` and `list_fonts`.
- **Keep clean footage clean**: avoid heavy unrequested vignettes/sharpen unless stylizing intentionally.
- **Visually verify with `preview_strip` / `preview_frame`** and run `diagnose_project` before calling `render_wait`.
- **Velocity envelope range**: `EnvelopeKind::Velocity` supports `-1.0` (`-100%` reverse) up to `+10.0` (`+1000%` fast-forward) via `set_envelope` or `add_beat_impact` (`velocity_ramp`).
