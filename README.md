# Regas

A native Rust nonlinear video editor with a **1:1 VEGAS Pro 22 dark UI**, built-in **OpenSVP GPU optical-flow interpolation + on-GPU frame blending**, **AVX2 SIMD 240fps → 60fps frame blending**, and **NVIDIA RTX CUDA + NVENC 4K 60fps** rendering — zero Python, zero VapourSynth, zero bloat.

## Highlights

- **1:1 VEGAS Pro 22 Dark Interface**
  - Neutral charcoal docking workspace with bottom tabs (`Explorer`, `Project Media`, `Video FX`, `Media Generator`, `Transitions`, `Project Notes`), visual 16:9 thumbnail grid, metadata info bars, lavender Video & dusty-rose Audio track headers with live stereo dB VU meters, huge top-left digital timecode, right-click context menus, drag-and-drop from Project Media directly onto any track, vertical track-to-track dragging, and bottom-left background peak/proxy progress bar.
- **Built-In OpenSVP OpenCL GPU Interpolation + On-GPU Frame Blending**
  - Statically embeds `open-svpflow` (`svpflow1` + `svpflow2` + `svpflow-capi`) directly inside the binary (loads `OpenCL.dll` at runtime).
  - Runs motion estimation and 4-slot × 16-phase weighted frame blending **fused in GPU registers** with static HUD/GUI anti-warp masking (`mask:{still:true}`), reading back **only the final 60fps frames** straight into NVENC.
  - Speed tiers (`Quality`, `Fast (2x)`, `Turbo (3x+)`, `Ludicrous`) + `2x / 3x / 4x` interpolation multipliers.
- **Native AVX2 SIMD 240fps → 60fps Frame Blending**
  - In-process Rayon + AVX2 (`x86-64-v3`) fixed-point (`SHIFT=15`) weighted frame blender with `Gaussian`, `Equal` (360° shutter), `Pyramid`, `Ascending`, and `Descending` curves — zero 8-bit darkening/banding and 3×–5× faster than FFmpeg CPU `tmix`.
  - Frame blending & interpolation run **only at render time (`Ctrl+M`)**, keeping 240fps clip importing and timeline scrubbing instant via pure-VRAM GPU fast-seek proxies.
- **Live 60fps OpenGL GLSL Video FX, Animated Pan/Crop & Transitions**
  - GPU-accelerated Color Grading (`Brightness`, `Contrast`, `Saturation`, `Gamma`, `Hue Shift`, `Temperature`, `Grayscale`, `Invert`), VEGAS Glow/Bloom, Sharpen, Gaussian Blur, Pixelate, Chromatic Aberration (RGB Split), Mirror X/Y, Vignette, Beat Flash, Camera Shake, **Start → End Keyframed Pan/Crop** (`Linear`, `Ease In`, `Ease Out`, `Ease In/Out`), and 9 transitions (`Crossfade`, `Dip to Black`, `White Beat Flash`, `Wipe Left/Right`, `Slide/Push`, `Iris Circle`, `Diagonal Wipe`, `Zoom Blur`).
- **YouTube 4K 2160p @ 60fps RTX CUDA + NVENC Presets**
  - `scale_cuda` Lanczos 4K upscaling in VRAM + `hevc_nvenc` **10-bit `main10`** (`-multipass fullres -cq 15 -b_ref_mode middle -aq-strength 10 -split_encode_mode forced`) & `h264_nvenc` **High** profile with full **BT.709** color preservation and locked 60fps CFR output.

## Quick Start

### Option 1 — Download Prebuilt Binary (Windows)
Grab `Regas.exe` from **[Releases](https://github.com/MichaelStetson/Regas-26/releases/latest)** and double-click to run.

> **Requirement:** `ffmpeg.exe` & `ffprobe.exe` on your `PATH` (or placed next to `Regas.exe` — Regas also auto-detects common Windows FFmpeg install folders, or you can point to it via `Options -> Locate ffmpeg.exe...`).

### Option 2 — Build From Source
Requires [Rust](https://rustup.rs/) (`1.89+`):

```bash
git clone https://github.com/MichaelStetson/Regas-26.git
cd Regas-26
cargo build --release
```

## VEGAS Pro Keyboard Shortcuts

| Action | Shortcut |
| --- | --- |
| Split Event at Playhead | `S` |
| Play / Stop | `Space` |
| Play / Pause in Place | `Enter` |
| Reverse / Stop / Fast-Forward Shuttle | `J` / `K` / `L` |
| Step Previous / Next Frame | `Left` / `Right` (or `Alt+Left` / `Alt+Right`) |
| Jump ±1 Second | `Ctrl+Left` / `Ctrl+Right` |
| Set Loop Region In / Out | `I` / `O` (or `Shift+Drag` on Ruler) |
| Toggle Loop Playback | `Q` |
| Toggle Snapping | `F8` |
| Toggle Automatic Crossfades | `Ctrl+Shift+X` |
| Toggle Auto-Ripple | `Ctrl+L` |
| Delete / Ripple Delete Event | `Del` / `Ctrl+Del` |
| Cut / Copy / Paste / Duplicate Event | `Ctrl+X` / `Ctrl+C` / `Ctrl+V` / `Ctrl+D` |
| Group / Ungroup Events | `G` / `U` |
| Multi-Select / Select All | `Ctrl+Click` / `Ctrl+A` |
| Time-Stretch Velocity | `Ctrl + Drag Clip Edge` |
| Direct Clip Opacity / Volume Envelope | `Alt + Drag Vertically on Clip` |
| Fade In / Fade Out | `Drag Top Corners of Clip` |
| Insert Marker / Jump to Marker 1–9 | `M` / `1`–`9` |
| Insert Video / Audio Track | `Ctrl+Shift+Q` / `Ctrl+Q` |
| Bypass Video FX | `Shift+B` |
| Zoom Timeline In / Out | `Up` / `Down` / Mouse Wheel |
| Scroll Timeline Horizontally | `Shift + Wheel` / `PageUp` / `PageDown` |
| Project Properties | `Alt+Enter` |
| Render As... | `Ctrl+M` |

## Credits

- Embedded GPU optical-flow & fused on-GPU blending engine powered by [`open-svpflow`](https://github.com/Z1xus/open-svpflow) (Apache-2.0).
- Blending & zero-readback architecture inspired by [`interpolini`](https://github.com/Z1xus/interpolini).
