# Regas

A free, native Rust nonlinear video editor for Windows, Linux, and macOS with a **1:1 VEGAS Pro 22 dark UI**, **GPU-accelerated compositing (`wgpu` D3D12 / Vulkan / OpenGL)**, **267 GPU video effects, 82 transitions & 38 generators**, **Frame Blending & Optical Flow**, **YouTube 4K 2160p @ 60fps NVENC**, and **OpenFX / VST3 / `.veg` project support**.

## Features

- **VEGAS Pro 22 Dockable Workspace & Workflow**
  - Freely resizable & dockable panels (`Explorer`, `Project Media`, `Video FX`, `Media Generator`, `Transitions`, `Color Grading`, `Video Preview`, `Trimmer`, `Master Bus`, `Scopes`), full VEGAS keyboard shortcuts (`S` split, `Space`/`Enter` play/pause, `J`/`K`/`L` shuttle, `I`/`O` loop, `U`/`G` ungroup/group, `M` markers, `Ctrl+Drag` edge time-stretch, envelopes & keyframes).
- **240fps → 60fps Frame Blending, Motion Blur & Optical Flow**
  - Projects default to **60 fps** with **Frame Blend** resampling enabled on GPU, plus **Optical Flow** resampling, VEGAS-style multi-subframe **Video Bus Motion Blur** (`Gaussian`, `Pyramid`, `Box`, asymmetric curves, up to 64 subframes), and GPU **Optical Flow** FX (`Slow Motion`, `Motion Blur`, `Warp Flow`).
- **267 GPU Effects, 82 Transitions, 38 Generators & 51 Audio FX**
  - Full color grading (wheels, curves, HSL, levels, white balance, `.cube` LUTs, ACES 1.3 OCIO), scopes, Pan/Crop & Track Motion keyframes (2D/3D), compositing modes, masking, motion tracking & stabilization, 51 audio FX, mixing console, loudness meters (EBU R 128), and **OpenFX 1.5** + **VST3 / VST2** plugin hosts.
- **YouTube 4K 2160p @ 60fps Hardware Encoding**
  - Built-in integer **60 fps** YouTube **NVENC** templates (`4K 2160p 60 fps` 68 Mbps AVC, `4K 2160p 60 fps 10-bit` 55 Mbps HEVC, `4K 2160p 60 fps AV1 10-bit`, `1440p 60 fps`, `1080p 60 fps`) using Windows Media Foundation hardware decode/encode on NVIDIA/AMD/Intel GPUs (and FFmpeg on Linux).
- **Project & Format Interchange**
  - Opens and saves `.regas` projects, imports **`.veg`** projects, EDL, FCP7 XML / FCPXML, and OpenTimelineIO (`.otio`), plus CLI (`regas-cli`) and MCP support.

## Download

Grab the standalone Windows executable (`Regas.exe`) from **[Releases](https://github.com/MichaelStetson/Regas-26/releases/latest)** and double-click to run.

## Build From Source

Requires [Rust](https://rustup.rs/) (`1.95+`):

```bash
git clone https://github.com/MichaelStetson/Regas-26.git
cd Regas-26
cargo build --release -p regas
```

The compiled executable will be at `target/release/regas.exe` (or `target/release/regas` on Linux/macOS).

## License

Licensed under the **GNU General Public License v3.0 or later** ([LICENSE](LICENSE), SPDX `GPL-3.0-or-later`).
