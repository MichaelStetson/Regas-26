<p align="center">
  <img src="assets/icon_256.png" alt="Regas Logo" width="96" />
</p>

<h1 align="center">Regas</h1>

<p align="center">
  A free, native Rust nonlinear video editor for <strong>Windows, Linux, and macOS</strong> with a <strong>1:1 VEGAS Pro 22 dark UI</strong>, <strong>GPU-accelerated compositing (<code>wgpu</code> D3D12 / Metal / Vulkan / OpenGL)</strong>, <strong>267 GPU video effects, 82 transitions &amp; 38 generators</strong>, <strong>Frame Blending &amp; Optical Flow</strong>, <strong>YouTube 4K 2160p @ 60fps NVENC</strong>, <strong>one-click auto-updates</strong>, and <strong>OpenFX / VST3 / <code>.veg</code> project support</strong>.
</p>

<p align="center">
  <a href="https://github.com/MichaelStetson/Regas-26/releases/latest"><strong>Download Latest Release (Windows · Linux · macOS)</strong></a>
</p>

---

## Showcase

### Dockable VEGAS Pro 22 Workspace & 267 GPU Video FX
![Regas Workspace & Video FX](assets/screenshots/workspace.png)

### 82 Hardware-Accelerated Transitions
![Regas Transitions](assets/screenshots/transitions.png)

### Built-In Color Grading, LUTs & Scopes
![Regas Color Grading](assets/screenshots/color_grading.png)

---

## Features

- **Cross-Platform Native Rust (Windows, Linux & macOS)**
  - Native GPU compositing via `wgpu` (**DirectX 12** on Windows, **Metal** on macOS, **Vulkan / OpenGL** on Linux), hardware decoding/encoding (**Media Foundation / NVENC** on Windows, **VideoToolbox / VA-API / NVENC via FFmpeg** on macOS & Linux), and **one-click SHA-256 verified auto-updating** across all three OSes.
- **VEGAS Pro 22 Dockable Workspace & Workflow**
  - Freely resizable & dockable panels (`Explorer`, `Project Media`, `Video FX`, `Media Generator`, `Transitions`, `Color Grading`, `Video Preview`, `Trimmer`, `Master Bus`, `Scopes`), full VEGAS keyboard shortcuts (`S` split, `Space`/`Enter` play/pause, `J`/`K`/`L` shuttle, `I`/`O` loop, `U`/`G` ungroup/group, `M` markers, `Ctrl+Drag` edge time-stretch, envelopes & keyframes).
- **Smooth High-FPS Playback & 240fps → 60fps Frame Blending**
  - Hardware DXVA/NVDEC decoding and GPU compositing with 60 fps strided preview on high-FPS timelines (120/240/360 fps) so playback stays fluid while scrubbing and exports retain every exact frame.
  - Projects default to **60 fps** with **Frame Blend** resampling enabled on GPU, plus **Optical Flow** resampling, VEGAS-style multi-subframe **Video Bus Motion Blur** (`Gaussian`, `Pyramid`, `Box`, asymmetric curves, up to 64 subframes), and GPU **Optical Flow** FX (`Slow Motion`, `Motion Blur`, `Warp Flow`).
- **267 GPU Effects, 82 Transitions, 38 Generators & 51 Audio FX**
  - Full color grading (wheels, curves, HSL, levels, white balance, `.cube` LUTs, ACES 1.3 OCIO), scopes, Pan/Crop & Track Motion keyframes (2D/3D), compositing modes, masking, motion tracking & stabilization, 51 audio FX, mixing console, loudness meters (EBU R 128), and **OpenFX 1.5** + **VST3 / VST2** plugin hosts.
- **YouTube 4K 2160p @ 60fps Hardware Encoding**
  - Built-in integer **60 fps** YouTube **NVENC** templates (`4K 2160p 60 fps` 68 Mbps AVC, `4K 2160p 60 fps 10-bit` 55 Mbps HEVC, `4K 2160p 60 fps AV1 10-bit`, `1440p 60 fps`, `1080p 60 fps`).
- **Project & Format Interchange**
  - Opens and saves `.regas` projects, imports **`.veg`** projects, EDL, FCP7 XML / FCPXML, and OpenTimelineIO (`.otio`), plus CLI (`regas-cli`) and MCP support.

## Download

Grab prebuilt binaries from **[Releases](https://github.com/MichaelStetson/Regas-26/releases/latest)**:

| Platform | Asset | Notes |
| --- | --- | --- |
| **Windows (x64)** | `Regas.exe` | Standalone executable — double-click to run |
| **Linux (x86_64 / ARM64)** | `Regas-linux-x86_64` / `Regas-linux-arm64` | `chmod +x Regas-linux-x86_64 && ./Regas-linux-x86_64` (requires FFmpeg & ALSA libs) |
| **macOS (Apple Silicon / Intel)** | `Regas-macos-arm64.app.zip` / `Regas-macos-x86_64.app.zip` | Unzip `Regas.app` (requires `brew install ffmpeg@7`; standalone `Regas-macos-*` binaries also included) |

## Build From Source

Requires [Rust](https://rustup.rs/) (`1.95+`):

### Windows
```powershell
git clone https://github.com/MichaelStetson/Regas-26.git
cd Regas-26
cargo build --release -p regas
```

### Linux (Ubuntu / Debian)
```bash
sudo apt-get install -y build-essential pkg-config libclang-dev libasound2-dev \
  libavcodec-dev libavformat-dev libavutil-dev libswscale-dev libswresample-dev \
  libxkbcommon-dev libxkbcommon-x11-dev
git clone https://github.com/MichaelStetson/Regas-26.git
cd Regas-26
cargo build --release -p regas
```

### macOS
```bash
brew install pkgconf ffmpeg@7
export PKG_CONFIG_PATH="$(brew --prefix ffmpeg@7)/lib/pkgconfig:$PKG_CONFIG_PATH"
git clone https://github.com/MichaelStetson/Regas-26.git
cd Regas-26
cargo build --release -p regas
```

The compiled executable will be at `target/release/regas.exe` (Windows) or `target/release/regas` (Linux/macOS).

## License

Licensed under the **GNU General Public License v3.0 or later** ([LICENSE](LICENSE), SPDX `GPL-3.0-or-later`).
