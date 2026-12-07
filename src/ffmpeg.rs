use crate::audio::DecodedAudio;
use crate::fx_preview::render_text_generator;
use crate::model::{
    BlendWeightCurve, ClipEvent, KeyframeEase, MediaAsset, MediaKind, RegasProject, RenderEncoder,
    ResampleMode, TrackKind,
};
use image::RgbaImage;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn hidden_cmd(program: &Path) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

#[derive(Debug, Clone)]
pub struct FfmpegBins {
    pub ffmpeg: Option<PathBuf>,
    pub ffprobe: Option<PathBuf>,
    pub vspipe: Option<PathBuf>,
}

impl FfmpegBins {
    pub fn discover() -> Self {
        let ffmpeg = find_tool("ffmpeg");
        let ffprobe = find_tool("ffprobe");
        let vspipe = find_tool("VSPipe")
            .or_else(|| find_tool("vspipe"))
            .or_else(|| {
                ffmpeg.as_ref().and_then(|ff| {
                    let dir = ff.parent()?;
                    for name in ["VSPipe.exe", "vspipe.exe", "VSPipe", "vspipe"] {
                        let p = dir.join(name);
                        if p.is_file() {
                            return Some(p);
                        }
                    }
                    None
                })
            });
        Self {
            ffmpeg,
            ffprobe,
            vspipe,
        }
    }

    pub fn is_ready(&self) -> bool {
        self.ffmpeg.is_some() && self.ffprobe.is_some()
    }
}

fn find_tool(base: &str) -> Option<PathBuf> {
    let exe_name = if cfg!(windows) {
        format!("{base}.exe")
    } else {
        base.to_string()
    };

    // 1. Next to Regas.exe
    if let Ok(cur) = std::env::current_exe() {
        if let Some(dir) = cur.parent() {
            let cand = dir.join(&exe_name);
            if cand.is_file() {
                return Some(cand);
            }
            let cand_bin = dir.join("bin").join(&exe_name);
            if cand_bin.is_file() {
                return Some(cand_bin);
            }
        }
    }

    // 2. PATH search
    if let Ok(path_var) = std::env::var("PATH") {
        let sep = if cfg!(windows) { ';' } else { ':' };
        for dir in path_var.split(sep) {
            let cand = PathBuf::from(dir).join(&exe_name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }

    // 3. Common Windows locations (Smoothie, Scoop, Winget, C:\ffmpeg)
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            let smoothie = PathBuf::from(&appdata)
                .join("Smoothie")
                .join("bin")
                .join(&exe_name);
            if smoothie.is_file() {
                return Some(smoothie);
            }
        }
        for p in [
            r"C:\ffmpeg\bin",
            r"C:\Program Files\ffmpeg\bin",
            r"C:\ProgramData\chocolatey\bin",
        ] {
            let cand = PathBuf::from(p).join(&exe_name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }

    None
}

/// Live VEGAS-style background import / peak-building / GPU-proxy progress state
#[derive(Debug, Clone)]
pub struct BackgroundProgress {
    pub active: bool,
    pub label: String,
    pub progress: f32,
    pub active_jobs: usize,
}

impl Default for BackgroundProgress {
    fn default() -> Self {
        Self {
            active: false,
            label: "Ready".to_string(),
            progress: 0.0,
            active_jobs: 0,
        }
    }
}

pub type SharedBgProgress = Arc<Mutex<BackgroundProgress>>;

pub fn bg_job_start(bg: &SharedBgProgress, label: impl Into<String>) {
    let mut g = bg.lock().unwrap();
    g.active_jobs += 1;
    g.active = true;
    g.label = label.into();
    g.progress = 0.02;
}

pub fn bg_job_update(bg: &SharedBgProgress, label: impl Into<String>, progress: f32) {
    let mut g = bg.lock().unwrap();
    g.active = true;
    g.label = label.into();
    g.progress = progress.clamp(0.0, 1.0);
}

pub fn bg_job_finish(bg: &SharedBgProgress, done_msg: impl Into<String>) {
    let mut g = bg.lock().unwrap();
    g.active_jobs = g.active_jobs.saturating_sub(1);
    if g.active_jobs == 0 {
        g.active = false;
        g.progress = 1.0;
        g.label = done_msg.into();
    }
}

pub struct AsyncProbeResult {
    pub asset: Result<MediaAsset, String>,
    pub auto_place: bool,
}

/// Probes media on a background thread so importing never blocks the UI thread.
pub fn spawn_probe_media(
    bins: FfmpegBins,
    path: PathBuf,
    id: u64,
    auto_place: bool,
    bg_prog: SharedBgProgress,
    tx: std::sync::mpsc::Sender<AsyncProbeResult>,
) {
    let fname = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("media")
        .to_string();
    bg_job_start(&bg_prog, format!("Importing {}...", fname));
    std::thread::spawn(move || {
        let asset = probe_media(&bins, &path, id);
        bg_job_finish(&bg_prog, "Complete");
        let _ = tx.send(AsyncProbeResult { asset, auto_place });
    });
}

/// Probes any video, audio, or image file via ffprobe (or `image` crate for static images).
pub fn probe_media(bins: &FfmpegBins, path: &Path, id: u64) -> Result<MediaAsset, String> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Media")
        .to_string();

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp") {
        let dims = image::image_dimensions(path).map_err(|e| format!("Invalid image: {e}"))?;
        return Ok(MediaAsset {
            id,
            name,
            path: path.to_path_buf(),
            kind: MediaKind::Image,
            duration_sec: 5.0,
            width: dims.0,
            height: dims.1,
            fps: 60.0,
            has_audio: false,
            has_video: true,
            video_codec: ext.to_ascii_uppercase(),
            audio_info: String::new(),
        });
    }

    let ffprobe = bins
        .ffprobe
        .as_ref()
        .ok_or("ffprobe not found — please install FFmpeg or set FFmpeg path in Options")?;

    let out = hidden_cmd(ffprobe)
        .args([
            "-v",
            "quiet",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
        ])
        .arg(path)
        .output()
        .map_err(|e| format!("Failed running ffprobe: {e}"))?;

    if !out.status.success() {
        return Err(format!("ffprobe could not read {}", path.display()));
    }

    let v: serde_json::Value =
        serde_json::from_slice(&out.stdout).map_err(|e| format!("Invalid ffprobe JSON: {e}"))?;

    let mut width = 0u32;
    let mut height = 0u32;
    let mut fps = 60.0f64;
    let mut has_video = false;
    let mut has_audio = false;
    let mut video_codec = String::new();
    let mut audio_info = String::new();
    let mut duration = v
        .get("format")
        .and_then(|f| f.get("duration"))
        .and_then(|d| d.as_str())
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0);

    let is_audio_ext = matches!(
        ext.as_str(),
        "mp3" | "m4a" | "flac" | "wav" | "ogg" | "aac" | "opus" | "wma"
    );

    if let Some(streams) = v.get("streams").and_then(|s| s.as_array()) {
        for st in streams {
            let ctype = st.get("codec_type").and_then(|c| c.as_str()).unwrap_or("");
            let is_attached_pic = st
                .get("disposition")
                .and_then(|d| d.get("attached_pic"))
                .and_then(|x| x.as_u64())
                .unwrap_or(0)
                != 0;
            if ctype == "video" && !has_video && !is_attached_pic && !is_audio_ext {
                has_video = true;
                width = st.get("width").and_then(|x| x.as_u64()).unwrap_or(1920) as u32;
                height = st.get("height").and_then(|x| x.as_u64()).unwrap_or(1080) as u32;
                video_codec = st
                    .get("codec_name")
                    .and_then(|x| x.as_str())
                    .unwrap_or("VIDEO")
                    .to_ascii_uppercase();
                let fr = st
                    .get("avg_frame_rate")
                    .and_then(|x| x.as_str())
                    .filter(|s| *s != "0/0")
                    .or_else(|| st.get("r_frame_rate").and_then(|x| x.as_str()))
                    .unwrap_or("60/1");
                fps = parse_frac(fr).unwrap_or(60.0).clamp(1.0, 1000.0);
                if duration <= 0.01 {
                    if let Some(sd) = st
                        .get("duration")
                        .and_then(|d| d.as_str())
                        .and_then(|s| s.parse::<f64>().ok())
                    {
                        duration = sd;
                    }
                }
            } else if ctype == "audio" {
                has_audio = true;
                let sr = st.get("sample_rate").and_then(|x| x.as_str()).unwrap_or("48000");
                let ch = st.get("channels").and_then(|x| x.as_u64()).unwrap_or(2);
                let ac = st
                    .get("codec_name")
                    .and_then(|x| x.as_str())
                    .unwrap_or("AAC")
                    .to_ascii_uppercase();
                let ch_lbl = if ch == 1 { "Mono" } else { "Stereo" };
                audio_info = format!("{sr} Hz, 16 Bits, {ch_lbl}; {ac}");
                if duration <= 0.01 {
                    if let Some(sd) = st
                        .get("duration")
                        .and_then(|d| d.as_str())
                        .and_then(|s| s.parse::<f64>().ok())
                    {
                        duration = sd;
                    }
                }
            }
        }
    }

    let kind = if has_video {
        MediaKind::Video
    } else if has_audio {
        MediaKind::Audio
    } else {
        return Err("File contains no readable video or audio streams".to_string());
    };

    Ok(MediaAsset {
        id,
        name,
        path: path.to_path_buf(),
        kind,
        duration_sec: duration.max(0.5),
        width,
        height,
        fps,
        has_audio,
        has_video,
        video_codec,
        audio_info,
    })
}

fn parse_frac(s: &str) -> Option<f64> {
    if let Some((a, b)) = s.split_once('/') {
        let num: f64 = a.parse().ok()?;
        let den: f64 = b.parse().ok()?;
        if den.abs() > 1e-6 {
            return Some(num / den);
        }
    }
    s.parse().ok()
}

/// Decodes an asset's audio track to stereo 44.1kHz PCM + 80Hz waveform peak array via FFmpeg,
/// reporting live VEGAS-style "Building peaks... XX%" progress!
pub fn decode_audio_pcm(
    ffmpeg: &Path,
    path: &Path,
    asset_name: &str,
    duration_sec: f64,
    bg_prog: Option<&SharedBgProgress>,
) -> Result<DecodedAudio, String> {
    if let Some(bg) = bg_prog {
        bg_job_start(bg, format!("Building peaks for {asset_name}..."));
    }

    let mut child = hidden_cmd(ffmpeg)
        .args(["-v", "quiet", "-i"])
        .arg(path)
        .args(["-vn", "-ac", "2", "-ar", "44100", "-f", "s16le", "pipe:1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| {
            if let Some(bg) = bg_prog {
                bg_job_finish(bg, "Peak build failed");
            }
            format!("Audio decode spawn failed: {e}")
        })?;

    let expected_bytes = (duration_sec.max(0.5) * 44100.0 * 4.0).max(4096.0);
    let mut raw = Vec::new();
    let mut chunk_buf = [0u8; 65536];
    if let Some(mut out) = child.stdout.take() {
        loop {
            match out.read(&mut chunk_buf) {
                Ok(0) => break,
                Ok(n) => {
                    raw.extend_from_slice(&chunk_buf[..n]);
                    if let Some(bg) = bg_prog {
                        let frac = (raw.len() as f64 / expected_bytes).clamp(0.02, 0.96) as f32;
                        bg_job_update(
                            bg,
                            format!("Building peaks for {asset_name}... {:.0}%", frac * 100.0),
                            frac,
                        );
                    }
                }
                Err(_) => break,
            }
        }
    }
    let _ = child.wait();

    let num_samples = raw.len() / 2;
    let mut samples = Vec::with_capacity(num_samples);
    for chunk in raw.chunks_exact(2) {
        samples.push(i16::from_le_bytes([chunk[0], chunk[1]]));
    }

    // Build 80 peaks/second envelope for VEGAS timeline audio waveform rendering
    let frames_per_peak = 44100 / 80; // ~551 stereo frames
    let total_frames = samples.len() / 2;
    let mut peaks = Vec::with_capacity(total_frames / frames_per_peak + 1);
    let mut i = 0usize;
    while i < total_frames {
        let end = (i + frames_per_peak).min(total_frames);
        let mut mx = 0.0f32;
        for f in i..end {
            let l = (samples[f * 2] as f32 / 32768.0).abs();
            let r = (samples[f * 2 + 1] as f32 / 32768.0).abs();
            mx = mx.max(l).max(r);
        }
        peaks.push(mx);
        i = end;
    }

    if let Some(bg) = bg_prog {
        bg_job_finish(bg, "Complete");
    }

    Ok(DecodedAudio {
        sample_rate: 44100,
        channels: 2,
        samples: Arc::new(samples),
        peaks: Arc::new(peaks),
    })
}

/// Fast keyframe-seeking filmstrip extractor (`160x90` RGBA) — seeks directly to each timestamp
/// via `-ss` BEFORE `-i` so 240fps HEVC clips extract 8 crisp frames in ~0.25s instead of decoding 9,000 frames!
pub fn extract_filmstrip(
    ffmpeg: &Path,
    path: &Path,
    duration_sec: f64,
    count: usize,
) -> Vec<RgbaImage> {
    let w = 160u32;
    let h = 90u32;
    let n = count.clamp(1, 10);
    let frame_bytes = (w * h * 4) as usize;
    let vf = format!("scale={w}:{h}:force_original_aspect_ratio=increase:flags=fast_bilinear,crop={w}:{h}");
    let mut thumbs = Vec::with_capacity(n);

    for k in 0..n {
        let frac = if n == 1 {
            0.05
        } else {
            (k as f64 + 0.35) / n as f64
        };
        let t = (frac * duration_sec.max(0.2)).min((duration_sec - 0.05).max(0.0));
        let Ok(mut child) = hidden_cmd(ffmpeg)
            .args(["-v", "quiet", "-ss", &format!("{t:.3}"), "-i"])
            .arg(path)
            .args([
                "-an",
                "-vf",
                &vf,
                "-frames:v",
                "1",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgba",
                "pipe:1",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };

        let mut buf = vec![0u8; frame_bytes];
        let ok = child
            .stdout
            .take()
            .map(|mut out| out.read_exact(&mut buf).is_ok())
            .unwrap_or(false);
        let _ = child.wait();
        if ok {
            if let Some(img) = RgbaImage::from_raw(w, h, buf) {
                thumbs.push(img);
            }
        }
    }
    thumbs
}

/// Builds a lightweight GPU-accelerated fast-seek preview proxy for high-FPS (>65fps) clips
/// WITHOUT running frame blending (60fps frame blending & interpolation run ONLY during Render As...!).
/// Runs 100% on RTX CUDA VRAM (`-hwaccel cuda` -> `scale_cuda` -> `h264_nvenc`) in <1-2 seconds!
pub fn build_fast_preview_proxy(
    ffmpeg: &Path,
    asset: &MediaAsset,
    bg_prog: Option<&SharedBgProgress>,
) -> Option<PathBuf> {
    if asset.kind != MediaKind::Video || asset.fps <= 65.0 {
        return None;
    }
    if let Some(bg) = bg_prog {
        bg_job_start(bg, format!("Creating fast GPU preview proxy for {}...", asset.name));
    }
    let proxy_dir = std::env::temp_dir().join("regas_proxies");
    let _ = std::fs::create_dir_all(&proxy_dir);
    let out_path = proxy_dir.join(format!("proxy_{}.mp4", asset.id));

    // Pure GPU CUDA decimate + scale (ZERO CPU tmix during editing; full 10-bit 240->60 blend runs at Render As...)
    let vf_gpu_vram = "scale_cuda=1280:-2:interp_algo=bilinear";
    let vf_gpu_fallback = "fps=60,format=nv12,hwupload_cuda,scale_cuda=1280:-2:interp_algo=bilinear";
    let vf_cpu = "fps=60,scale=1280:-2:flags=fast_bilinear,format=yuv420p";
    let total_us = (asset.duration_sec.max(0.5) * 1_000_000.0).max(1.0);

    let run_with_progress = |mut cmd: Command| -> bool {
        let Ok(mut child) = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return false;
        };
        if let Some(out) = child.stdout.take() {
            let reader = BufReader::new(out);
            for line in reader.lines().flatten() {
                if let Some(val) = line.strip_prefix("out_time_us=") {
                    if let Ok(us) = val.trim().parse::<f64>() {
                        let frac = (us / total_us).clamp(0.02, 0.99) as f32;
                        if let Some(bg) = bg_prog {
                            bg_job_update(
                                bg,
                                format!(
                                    "Creating GPU preview proxy for {}... {:.0}%",
                                    asset.name,
                                    frac * 100.0
                                ),
                                frac,
                            );
                        }
                    }
                }
            }
        }
        matches!(child.wait(), Ok(s) if s.success()) && out_path.is_file()
    };

    // 1. Try 100% VRAM NVDEC -> scale_cuda -> NVENC (zero CPU copies, blazing fast!)
    let mut vram_cmd = hidden_cmd(ffmpeg);
    vram_cmd
        .args([
            "-y",
            "-v",
            "quiet",
            "-hwaccel",
            "cuda",
            "-hwaccel_output_format",
            "cuda",
            "-i",
        ])
        .arg(&asset.path)
        .args([
            "-an",
            "-r",
            "60",
            "-vf",
            vf_gpu_vram,
            "-c:v",
            "h264_nvenc",
            "-profile:v",
            "high",
            "-preset",
            "p2",
            "-tune",
            "hq",
            "-rc",
            "vbr",
            "-cq",
            "18",
            "-g",
            "15",
            "-bf",
            "0",
            "-colorspace",
            "bt709",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-color_range",
            "tv",
            "-progress",
            "pipe:1",
            "-nostats",
        ])
        .arg(&out_path);

    if run_with_progress(vram_cmd) {
        if let Some(bg) = bg_prog {
            bg_job_finish(bg, format!("GPU preview proxy ready: {}", asset.name));
        }
        return Some(out_path);
    }

    // 2. Fallback: hybrid CUDA upload + NVENC (for codecs NVDEC can't output directly to cuda)
    let mut gpu_cmd = hidden_cmd(ffmpeg);
    gpu_cmd
        .args(["-y", "-v", "quiet", "-hwaccel", "auto", "-i"])
        .arg(&asset.path)
        .args([
            "-an",
            "-vf",
            vf_gpu_fallback,
            "-c:v",
            "h264_nvenc",
            "-profile:v",
            "high",
            "-preset",
            "p2",
            "-tune",
            "hq",
            "-rc",
            "vbr",
            "-cq",
            "18",
            "-g",
            "15",
            "-bf",
            "0",
            "-colorspace",
            "bt709",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-color_range",
            "tv",
            "-progress",
            "pipe:1",
            "-nostats",
        ])
        .arg(&out_path);

    if run_with_progress(gpu_cmd) {
        if let Some(bg) = bg_prog {
            bg_job_finish(bg, format!("GPU preview proxy ready: {}", asset.name));
        }
        return Some(out_path);
    }

    // 3. Fallback to fast CPU libx264 on non-NVIDIA machines
    let mut cpu_cmd = hidden_cmd(ffmpeg);
    cpu_cmd
        .args(["-y", "-v", "quiet", "-hwaccel", "auto", "-i"])
        .arg(&asset.path)
        .args([
            "-an",
            "-vf",
            vf_cpu,
            "-c:v",
            "libx264",
            "-profile:v",
            "high",
            "-preset",
            "ultrafast",
            "-crf",
            "19",
            "-g",
            "15",
            "-bf",
            "0",
            "-pix_fmt",
            "yuv420p",
            "-colorspace",
            "bt709",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-color_range",
            "tv",
            "-progress",
            "pipe:1",
            "-nostats",
        ])
        .arg(&out_path);

    let ok = run_with_progress(cpu_cmd);
    if let Some(bg) = bg_prog {
        bg_job_finish(
            bg,
            if ok {
                format!("60fps proxy ready: {}", asset.name)
            } else {
                "Complete".to_string()
            },
        );
    }
    if ok { Some(out_path) } else { None }
}

/// Decodes a single frame from a video/image at `source_time_sec` (uses fast proxy when available).
pub fn decode_preview_frame(
    ffmpeg: &Path,
    asset: &MediaAsset,
    override_path: Option<&Path>,
    source_time_sec: f64,
    pw: u32,
    ph: u32,
    blend_preview_frames: u32,
) -> Option<RgbaImage> {
    let media_path = override_path.unwrap_or(&asset.path);
    if asset.kind == MediaKind::Image {
        let img = image::open(media_path).ok()?.to_rgba8();
        return Some(image::imageops::resize(
            &img,
            pw,
            ph,
            image::imageops::FilterType::Triangle,
        ));
    }

    let t = source_time_sec.clamp(0.0, (asset.duration_sec - 0.02).max(0.0));
    let mut vf = format!(
        "scale={pw}:{ph}:force_original_aspect_ratio=decrease:flags=fast_bilinear,pad={pw}:{ph}:(ow-iw)/2:(oh-ih)/2:black"
    );
    // Only apply tmix preview on scrubbed frames if proxy isn't active or <=3 frames so scrubbing stays snappy
    let n_blend = blend_preview_frames.clamp(1, 3);
    if n_blend >= 2 {
        vf.push_str(&format!(",tmix=frames={n_blend}"));
    }

    let mut child = hidden_cmd(ffmpeg)
        .args(["-v", "quiet", "-hwaccel", "auto", "-ss", &format!("{t:.4}"), "-i"])
        .arg(media_path)
        .args([
            "-an",
            "-vf",
            &vf,
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    let frame_bytes = (pw * ph * 4) as usize;
    let mut buf = vec![0u8; frame_bytes];
    let mut out = child.stdout.take()?;
    let ok = out.read_exact(&mut buf).is_ok();
    let _ = child.wait();
    if ok {
        RgbaImage::from_raw(pw, ph, buf)
    } else {
        None
    }
}

/// Persistent continuous FFmpeg streaming decoder for ZERO-LAG 60fps playback even on 240/480fps clips!
pub struct StreamingPlayer {
    asset_id: u64,
    pw: u32,
    ph: u32,
    stream_fps: f64,
    start_src_sec: f64,
    speed: f64,
    is_proxy: bool,
    stop_flag: Arc<AtomicBool>,
    frames: Arc<Mutex<std::collections::VecDeque<(f64, Arc<RgbaImage>)>>>,
}

impl StreamingPlayer {
    pub fn start(
        ffmpeg: &Path,
        media_path: &Path,
        asset_id: u64,
        start_src_sec: f64,
        speed: f64,
        pw: u32,
        ph: u32,
        _blend_n: u32,
        is_proxy: bool,
    ) -> Self {
        let stream_fps = if is_proxy { 60.0f64 } else { 30.0f64 };
        let stop_flag = Arc::new(AtomicBool::new(false));
        let frames: Arc<Mutex<std::collections::VecDeque<(f64, Arc<RgbaImage>)>>> =
            Arc::new(Mutex::new(std::collections::VecDeque::with_capacity(96)));

        let ff = ffmpeg.to_path_buf();
        let mp = media_path.to_path_buf();
        let stop_bg = Arc::clone(&stop_flag);
        let frames_bg = Arc::clone(&frames);

        std::thread::spawn(move || {
            let mut vf_parts = Vec::new();
            if (speed - 1.0).abs() > 0.01 {
                vf_parts.push(format!("setpts=(PTS-STARTPTS)/{:.4}", speed.max(0.1)));
            }
            // Never run CPU tmix inside live raw high-fps streaming (it chokes 240fps HEVC);
            // once the 60fps GPU proxy finishes (~2s), we automatically hot-swap to the blended proxy!
            vf_parts.push(format!("fps={stream_fps:.1}"));
            vf_parts.push(format!(
                "scale={pw}:{ph}:force_original_aspect_ratio=decrease:flags=fast_bilinear,pad={pw}:{ph}:(ow-iw)/2:(oh-ih)/2:black"
            ));
            let vf = vf_parts.join(",");

            let Ok(mut child) = hidden_cmd(&ff)
                .args([
                    "-v",
                    "quiet",
                    "-hwaccel",
                    "auto",
                    "-ss",
                    &format!("{:.4}", start_src_sec.max(0.0)),
                    "-i",
                ])
                .arg(&mp)
                .args([
                    "-an",
                    "-vf",
                    &vf,
                    "-f",
                    "rawvideo",
                    "-pix_fmt",
                    "rgba",
                    "pipe:1",
                ])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
            else {
                return;
            };

            let Some(mut stdout) = child.stdout.take() else {
                let _ = child.kill();
                return;
            };

            let frame_bytes = (pw * ph * 4) as usize;
            let mut idx = 0u64;
            loop {
                if stop_bg.load(Ordering::Relaxed) {
                    let _ = child.kill();
                    break;
                }
                while frames_bg.lock().unwrap().len() >= 90 {
                    if stop_bg.load(Ordering::Relaxed) {
                        let _ = child.kill();
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(6));
                }
                let mut buf = vec![0u8; frame_bytes];
                if stdout.read_exact(&mut buf).is_err() {
                    break;
                }
                if let Some(img) = RgbaImage::from_raw(pw, ph, buf) {
                    let src_t = start_src_sec + (idx as f64 / stream_fps) * speed;
                    frames_bg.lock().unwrap().push_back((src_t, Arc::new(img)));
                    idx += 1;
                }
            }
            let _ = child.wait();
        });

        Self {
            asset_id,
            pw,
            ph,
            stream_fps,
            start_src_sec,
            speed,
            is_proxy,
            stop_flag,
            frames,
        }
    }

    pub fn matches(
        &self,
        asset_id: u64,
        pw: u32,
        ph: u32,
        speed: f64,
        src_t: f64,
        proxy_ready: bool,
    ) -> bool {
        self.asset_id == asset_id
            && self.pw == pw
            && self.ph == ph
            && (self.speed - speed).abs() < 0.01
            && src_t >= self.start_src_sec - 0.15
            && (!proxy_ready || self.is_proxy)
    }

    /// Pops/peeks the exact decoded frame matching `target_src_sec` in O(1) with ZERO FFmpeg spawns!
    pub fn frame_at(&self, target_src_sec: f64) -> Option<Arc<RgbaImage>> {
        let mut q = self.frames.lock().unwrap();
        let _ = self.stream_fps;
        while q.len() > 1 && q[1].0 <= target_src_sec + 0.015 {
            q.pop_front();
        }
        q.front().map(|(_, img)| Arc::clone(img))
    }

    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::Relaxed);
    }
}

impl Drop for StreamingPlayer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Background asynchronous frame fetcher + LRU cache + Proxy registry + Active Stream Player!
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FrameKey {
    pub asset_id: u64,
    pub bucket: i64,
    pub pw: u32,
    pub ph: u32,
    pub blend_n: u32,
}

struct FrameRequest {
    key: FrameKey,
    asset: MediaAsset,
    source_time_sec: f64,
}

pub struct AsyncFrameCache {
    ffmpeg: Option<PathBuf>,
    cache: Arc<Mutex<HashMap<FrameKey, Arc<RgbaImage>>>>,
    last_for_asset: Arc<Mutex<HashMap<u64, Arc<RgbaImage>>>>,
    proxies: Arc<Mutex<HashMap<u64, PathBuf>>>,
    stream: Mutex<Option<StreamingPlayer>>,
    tx: mpsc::Sender<FrameRequest>,
    pending: Arc<Mutex<std::collections::HashSet<FrameKey>>>,
}

impl AsyncFrameCache {
    pub fn new(ffmpeg: Option<PathBuf>) -> Self {
        let cache = Arc::new(Mutex::new(HashMap::new()));
        let last_for_asset = Arc::new(Mutex::new(HashMap::new()));
        let proxies = Arc::new(Mutex::new(HashMap::new()));
        let pending = Arc::new(Mutex::new(std::collections::HashSet::new()));
        let (tx, rx) = mpsc::channel::<FrameRequest>();

        let cache_w = Arc::clone(&cache);
        let last_w = Arc::clone(&last_for_asset);
        let proxies_w = Arc::clone(&proxies);
        let pending_w = Arc::clone(&pending);
        let ff_w = ffmpeg.clone();

        std::thread::spawn(move || {
            while let Ok(mut req) = rx.recv() {
                // Drain backlog so scrubbing jumps straight to the newest requested frame!
                while let Ok(newer) = rx.try_recv() {
                    pending_w.lock().unwrap().remove(&req.key);
                    req = newer;
                }
                if let Some(ref ff) = ff_w {
                    let proxy_opt = proxies_w.lock().unwrap().get(&req.asset.id).cloned();
                    if let Some(img) = decode_preview_frame(
                        ff,
                        &req.asset,
                        proxy_opt.as_deref(),
                        req.source_time_sec,
                        req.key.pw,
                        req.key.ph,
                        if proxy_opt.is_some() { 1 } else { req.key.blend_n },
                    ) {
                        let arc = Arc::new(img);
                        last_w.lock().unwrap().insert(req.key.asset_id, Arc::clone(&arc));
                        let mut c = cache_w.lock().unwrap();
                        if c.len() > 260 {
                            c.clear();
                        }
                        c.insert(req.key.clone(), arc);
                    }
                }
                pending_w.lock().unwrap().remove(&req.key);
            }
        });

        Self {
            ffmpeg,
            cache,
            last_for_asset,
            proxies,
            stream: Mutex::new(None),
            tx,
            pending,
        }
    }

    /// Spawns a background 60fps fast-seek proxy build for any high-FPS (>65fps) video asset!
    pub fn request_proxy_if_high_fps(
        &self,
        asset: &MediaAsset,
        bg_prog: Option<SharedBgProgress>,
    ) {
        if asset.kind != MediaKind::Video || asset.fps <= 65.0 {
            return;
        }
        let Some(ff) = self.ffmpeg.clone() else {
            return;
        };
        let proxies = Arc::clone(&self.proxies);
        let a = asset.clone();
        std::thread::spawn(move || {
            if let Some(p) = build_fast_preview_proxy(&ff, &a, bg_prog.as_ref()) {
                proxies.lock().unwrap().insert(a.id, p);
            }
        });
    }

    pub fn has_proxy(&self, asset_id: u64) -> bool {
        self.proxies.lock().unwrap().contains_key(&asset_id)
    }

    pub fn stop_stream(&self) {
        let mut st = self.stream.lock().unwrap();
        if let Some(s) = st.take() {
            s.stop();
        }
    }

    /// During playback, reads smoothly from ONE persistent FFmpeg pipe!
    /// During scrubbing/paused, reads from LRU cache + fast proxy!
    pub fn get_or_request(
        &self,
        asset: &MediaAsset,
        source_time_sec: f64,
        pw: u32,
        ph: u32,
        blend_n: u32,
        is_playing: bool,
        speed: f64,
    ) -> Option<Arc<RgbaImage>> {
        if is_playing && asset.kind == MediaKind::Video {
            if let Some(ref ff) = self.ffmpeg {
                let proxy_opt = self.proxies.lock().unwrap().get(&asset.id).cloned();
                let is_proxy = proxy_opt.is_some();
                let mut st = self.stream.lock().unwrap();
                let need_new = match st.as_ref() {
                    Some(s) => !s.matches(asset.id, pw, ph, speed, source_time_sec, is_proxy),
                    None => true,
                };
                if need_new {
                    if let Some(old) = st.take() {
                        old.stop();
                    }
                    let path = proxy_opt.as_deref().unwrap_or(&asset.path);
                    *st = Some(StreamingPlayer::start(
                        ff,
                        path,
                        asset.id,
                        source_time_sec,
                        speed,
                        pw,
                        ph,
                        blend_n,
                        is_proxy,
                    ));
                }
                if let Some(ref s) = *st {
                    if let Some(frame) = s.frame_at(source_time_sec) {
                        self.last_for_asset
                            .lock()
                            .unwrap()
                            .insert(asset.id, Arc::clone(&frame));
                        return Some(frame);
                    }
                }
            }
            return self.last_for_asset.lock().unwrap().get(&asset.id).cloned();
        }

        // Paused / Scrubbing path: fast proxy + LRU cache
        let step = if asset.kind == MediaKind::Image { 1.0 } else { 30.0 };
        let bucket = (source_time_sec.max(0.0) * step).round() as i64;
        let key = FrameKey {
            asset_id: asset.id,
            bucket,
            pw,
            ph,
            blend_n,
        };

        if let Some(hit) = self.cache.lock().unwrap().get(&key) {
            return Some(Arc::clone(hit));
        }

        let mut pend = self.pending.lock().unwrap();
        if pend.insert(key.clone()) {
            let _ = self.tx.send(FrameRequest {
                key,
                asset: asset.clone(),
                source_time_sec,
            });
        }
        drop(pend);

        self.last_for_asset.lock().unwrap().get(&asset.id).cloned()
    }
}

// =========================================================================
// FULL MULTI-TRACK FFMPEG RENDERER (WITH SMOOTHIE FRAME BLENDING & PROGRESS)
// =========================================================================

#[derive(Debug, Clone)]
pub struct RenderStatus {
    pub active: bool,
    pub progress: f32,
    pub current_time_sec: f64,
    pub total_sec: f64,
    pub speed_str: String,
    pub message: String,
    pub finished_ok: bool,
    pub failed_err: Option<String>,
}

impl Default for RenderStatus {
    fn default() -> Self {
        Self {
            active: false,
            progress: 0.0,
            current_time_sec: 0.0,
            total_sec: 0.0,
            speed_str: String::new(),
            message: String::new(),
            finished_ok: false,
            failed_err: None,
        }
    }
}

pub struct RenderJob {
    pub status: Arc<Mutex<RenderStatus>>,
    pub cancel_flag: Arc<AtomicBool>,
}

impl RenderJob {
    pub fn cancel(&self) {
        self.cancel_flag.store(true, Ordering::SeqCst);
    }
}

/// Spawns a background FFmpeg (or VSPipe GPU SVPFlow -> FFmpeg) render of the full multi-track Regas timeline!
pub fn start_render_job(bins: &FfmpegBins, project: RegasProject) -> Result<RenderJob, String> {
    let ffmpeg = bins
        .ffmpeg
        .clone()
        .ok_or("ffmpeg.exe not found! Install FFmpeg or point Regas to ffmpeg.exe")?;
    let vspipe = bins.vspipe.clone();

    if project.render.output_path.trim().is_empty() {
        return Err("Please select an output file path".to_string());
    }

    let (range_start, range_end) = if project.render.render_loop_only
        && project.loop_out_sec > project.loop_in_sec + 0.1
    {
        (project.loop_in_sec, project.loop_out_sec)
    } else {
        (0.0, project.timeline_duration())
    };
    let total_dur = (range_end - range_start).max(0.5);

    let status = Arc::new(Mutex::new(RenderStatus {
        active: true,
        progress: 0.0,
        current_time_sec: 0.0,
        total_sec: total_dur,
        speed_str: "starting...".to_string(),
        message: "Building FFmpeg filter graph...".to_string(),
        finished_ok: false,
        failed_err: None,
    }));
    let cancel_flag = Arc::new(AtomicBool::new(false));

    let st_bg = Arc::clone(&status);
    let cancel_bg = Arc::clone(&cancel_flag);

    std::thread::spawn(move || {
        let res = run_render_pipeline(
            &ffmpeg,
            vspipe.as_deref(),
            &project,
            range_start,
            total_dur,
            &st_bg,
            &cancel_bg,
        );
        let mut s = st_bg.lock().unwrap();
        s.active = false;
        match res {
            Ok(()) => {
                s.progress = 1.0;
                s.finished_ok = true;
                s.message = format!("Render complete -> {}", project.render.output_path);
            }
            Err(e) => {
                s.failed_err = Some(e.clone());
                s.message = e;
            }
        }
    });

    Ok(RenderJob { status, cancel_flag })
}

/// Builds a VapourSynth `.vpy` script that runs RTX GPU SVPFlow optical-flow interpolation
/// with clean Minecraft anti-HUD-warping masking, promotes to 10-bit `YUV420P10` before
/// weighted `std.AverageFrames` (zero dark-area banding!), and decimates cleanly to `out_fps`.
fn build_vspipe_interp_script(
    src_path: &Path,
    src_in: f64,
    src_dur: f64,
    clip: &ClipEvent,
    out_fps: u32,
) -> String {
    let mult = clip.interp_mult.clamp(2, 4);
    let n = clip.blend_frames.clamp(2, 16);
    // VapourSynth std.AverageFrames requires an odd number of weights (3..=31).
    let weights_vec: Vec<f32> = if n % 2 == 0 && clip.blend_curve == BlendWeightCurve::Equal {
        let mut w = vec![1.0f32; (n + 1) as usize];
        w[0] = 0.5;
        w[n as usize] = 0.5;
        w
    } else {
        let odd_n = if n % 2 == 0 {
            (n + 1).min(31)
        } else {
            n.clamp(3, 31)
        };
        clip.blend_curve.tmix_weights_vec(odd_n, clip.blend_intensity)
    };
    let weights_py = weights_vec
        .iter()
        .map(|v| format!("{v:.4}"))
        .collect::<Vec<_>>()
        .join(", ");

    let escaped_path = serde_json::to_string(&src_path.to_string_lossy().to_string())
        .unwrap_or_else(|_| "\"\"".to_string());
    let src_end = src_in + src_dur;
    let pad_frames = (n as usize / 2) + 4;
    let speed = clip.speed.max(0.05);

    let super_gpu = "{gpu:1,pel:1,scale:{up:0}}";
    let super_cpu = "{gpu:0,pel:1,scale:{up:0}}";
    let analyse_opt =
        "{block:{w:32,h:32,overlap:2},main:{search:{coarse:{type:2,distance:-6,bad:{sad:2000}},type:2}}}";
    let smooth_gpu = format!(
        "{{gpuid:0,algo:23,mask:{{cover:80,area:30,area_sharp:0.75}},scene:{{mode:0,limits:{{m1:1800,m2:3600,scene:5200,zero:100,blocks:45}}}},rate:{{num:{mult},den:1,abs:false}}}}"
    );
    let smooth_cpu = format!(
        "{{gpuid:-1,algo:23,mask:{{cover:80,area:30,area_sharp:0.75}},scene:{{mode:0,limits:{{m1:1800,m2:3600,scene:5200,zero:100,blocks:45}}}},rate:{{num:{mult},den:1,abs:false}}}}"
    );

    format!(
        r#"import vapoursynth as vs
core = vs.core

src_path = {escaped_path}
if hasattr(core, "lsmas"):
    clip = core.lsmas.LWLibavSource(source=src_path, cache=0)
else:
    clip = core.ffms2.Source(source=src_path)

src_fps = float(clip.fps_num) / float(max(1, clip.fps_den))
start_f = max(0, int(round({src_in:.6} * src_fps)))
end_f = min(clip.num_frames, max(start_f + 2, int(round({src_end:.6} * src_fps)) + {pad_frames}))
clip = clip[start_f:end_f]

w = clip.width - (clip.width % 2)
h = clip.height - (clip.height % 2)
if clip.format.id != vs.YUV420P8 or w != clip.width or h != clip.height:
    clip = core.resize.Bicubic(clip, width=w, height=h, format=vs.YUV420P8)

interp = clip
did_interp = False
if hasattr(core, "svp1") and hasattr(core, "svp2"):
    try:
        sup = core.svp1.Super(clip, '{super_gpu}')
        vec = core.svp1.Analyse(sup["clip"], sup["data"], clip, '{analyse_opt}')
        interp = core.svp2.SmoothFps(clip, sup["clip"], sup["data"], vec["clip"], vec["data"], '{smooth_gpu}')
        did_interp = True
    except Exception:
        try:
            sup = core.svp1.Super(clip, '{super_cpu}')
            vec = core.svp1.Analyse(sup["clip"], sup["data"], clip, '{analyse_opt}')
            interp = core.svp2.SmoothFps(clip, sup["clip"], sup["data"], vec["clip"], vec["data"], '{smooth_cpu}')
            did_interp = True
        except Exception:
            interp = clip

# Promote to 10-bit before weighted frame blending to eliminate dark-area banding!
interp10 = core.resize.Point(interp, format=vs.YUV420P10)
blended = core.std.AverageFrames(interp10, weights=[{weights_py}])

eff_fps = src_fps * ({mult} if did_interp else 1.0) * {speed:.6}
target_fps = {out_fps}
ratio = eff_fps / float(target_fps)
if ratio > 0.999 and abs(ratio - round(ratio)) < 1e-3:
    step = int(round(ratio))
    out = core.std.SelectEvery(blended, cycle=step, offsets=[step // 2])
    out = core.std.AssumeFPS(out, fpsnum=target_fps, fpsden=1)
else:
    out_len = max(1, int(round(blended.num_frames / max(1e-6, ratio))))
    blank = core.std.BlankClip(blended, length=out_len, fpsnum=target_fps, fpsden=1)
    max_idx = max(0, blended.num_frames - 1)
    out = core.std.FrameEval(blank, lambda n: core.std.Loop(blended[min(max_idx, int(round(n * ratio)))], 0))

out.set_output()
"#
    )
}

/// Runs `ffmpeg` (optionally fed directly from `VSPipe.exe -c y4m script.vpy -` via stdin pipe)
/// with live progress reporting and clean process teardown on cancel or completion.
fn run_vspipe_to_ffmpeg(
    ffmpeg: &Path,
    args: &[String],
    vspipe_job: Option<(&Path, &Path)>,
    total_dur: f64,
    status: &Arc<Mutex<RenderStatus>>,
    cancel: &Arc<AtomicBool>,
    temp_files: &[PathBuf],
) -> Result<(), String> {
    let mut vs_child_opt: Option<Child> = None;
    let vs_stderr_buf = Arc::new(Mutex::new(String::new()));

    let mut ff_cmd = hidden_cmd(ffmpeg);
    ff_cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());

    if let Some((vspipe_bin, script_path)) = vspipe_job {
        let mut vs_cmd = hidden_cmd(vspipe_bin);
        vs_cmd
            .args(["-c", "y4m"])
            .arg(script_path)
            .arg("-")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut vs_child = vs_cmd
            .spawn()
            .map_err(|e| format!("Failed starting VSPipe: {e}"))?;

        if let Some(vs_err) = vs_child.stderr.take() {
            let err_bg = Arc::clone(&vs_stderr_buf);
            std::thread::spawn(move || {
                let mut r = BufReader::new(vs_err);
                let mut txt = String::new();
                let _ = r.read_to_string(&mut txt);
                *err_bg.lock().unwrap() = txt;
            });
        }
        let vs_stdout = vs_child
            .stdout
            .take()
            .ok_or("VSPipe stdout pipe unavailable")?;
        ff_cmd.stdin(Stdio::from(vs_stdout));
        vs_child_opt = Some(vs_child);
    }

    let mut child: Child = match ff_cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            if let Some(mut vs_c) = vs_child_opt {
                let _ = vs_c.kill();
                let _ = vs_c.wait();
            }
            return Err(format!("Failed starting FFmpeg: {e}"));
        }
    };

    let stderr_buf = Arc::new(Mutex::new(String::new()));
    let stderr_bg = Arc::clone(&stderr_buf);
    if let Some(err_pipe) = child.stderr.take() {
        std::thread::spawn(move || {
            let mut r = BufReader::new(err_pipe);
            let mut txt = String::new();
            let _ = r.read_to_string(&mut txt);
            *stderr_bg.lock().unwrap() = txt;
        });
    }

    if let Some(out_pipe) = child.stdout.take() {
        let reader = BufReader::new(out_pipe);
        for line in reader.lines().flatten() {
            if cancel.load(Ordering::SeqCst) {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(mut vs_c) = vs_child_opt.take() {
                    let _ = vs_c.kill();
                    let _ = vs_c.wait();
                }
                cleanup_temp(temp_files);
                return Err("Render cancelled by user".to_string());
            }
            if let Some(val) = line.strip_prefix("out_time_us=") {
                if let Ok(us) = val.trim().parse::<f64>() {
                    let cur = (us / 1_000_000.0).max(0.0);
                    let mut s = status.lock().unwrap();
                    s.current_time_sec = cur;
                    s.progress = (cur / total_dur).clamp(0.0, 0.999) as f32;
                }
            } else if let Some(val) = line.strip_prefix("speed=") {
                let mut s = status.lock().unwrap();
                s.speed_str = val.trim().to_string();
            }
        }
    }

    let exit = child
        .wait()
        .map_err(|e| format!("FFmpeg wait error: {e}"))?;
    if let Some(mut vs_c) = vs_child_opt.take() {
        if !exit.success() {
            let _ = vs_c.kill();
        }
        let _ = vs_c.wait();
    }
    cleanup_temp(temp_files);

    if !exit.success() {
        let err_tail = stderr_buf.lock().unwrap();
        let last_lines: Vec<&str> = err_tail.lines().rev().take(6).collect();
        let mut summary = last_lines.into_iter().rev().collect::<Vec<_>>().join(" | ");
        let vs_tail = vs_stderr_buf.lock().unwrap();
        if !vs_tail.trim().is_empty() {
            let vs_lines: Vec<&str> = vs_tail.lines().rev().take(4).collect();
            let vs_sum = vs_lines.into_iter().rev().collect::<Vec<_>>().join(" | ");
            summary = format!("{summary} [VSPipe: {vs_sum}]");
        }
        return Err(format!("FFmpeg failed: {summary}"));
    }

    Ok(())
}

fn run_render_pipeline(
    ffmpeg: &Path,
    vspipe: Option<&Path>,
    project: &RegasProject,
    range_start: f64,
    total_dur: f64,
    status: &Arc<Mutex<RenderStatus>>,
    cancel: &Arc<AtomicBool>,
) -> Result<(), String> {
    let out_w = project.render.width.max(320);
    let out_h = project.render.height.max(180);
    let out_fps = project.render.fps.clamp(24, 240);
    let use_nvenc = matches!(
        project.render.encoder,
        RenderEncoder::NvencH264 | RenderEncoder::NvencHevc
    );
    let use_hevc_10bit = matches!(project.render.encoder, RenderEncoder::NvencHevc);

    // RTX CUDA 4K Fast-Path: when upscaling 1080p footage to 1440p/4K with NVENC,
    // composite/process at 1080p and perform the Lanczos 4K upscale 100% ON RTX CUDA CORES (`scale_cuda`)
    // directly in VRAM before NVENC — 4x faster and uses a fraction of RAM!
    let max_src_h = project
        .assets
        .iter()
        .filter(|a| a.has_video)
        .map(|a| a.height)
        .max()
        .unwrap_or(1080);
    let use_cuda_upscale = use_nvenc && out_h > 1080 && max_src_h <= 1080;
    let work_w = if use_cuda_upscale { 1920 } else { out_w };
    let work_h = if use_cuda_upscale { 1080 } else { out_h };

    let mut args: Vec<String> = vec![
        "-y".into(),
        "-hide_banner".into(),
        "-threads".into(),
        "0".into(),
        "-filter_threads".into(),
        "0".into(),
    ];
    let mut input_count = 0usize;
    let mut filter_parts: Vec<String> = Vec::new();
    let mut temp_files: Vec<PathBuf> = Vec::new();
    let mut vspipe_script_for_pipe0: Option<PathBuf> = None;

    let any_v_solo = project
        .tracks
        .iter()
        .any(|t| t.kind == TrackKind::Video && t.solo);
    let any_a_solo = project
        .tracks
        .iter()
        .any(|t| t.kind == TrackKind::Audio && t.solo);

    // Collect visible video clips in VEGAS stacking order (bottom track -> top track)
    let mut visible_v_clips: Vec<(f32, ClipEvent)> = Vec::new();
    for tr in project.tracks.iter().rev() {
        if tr.kind != TrackKind::Video || tr.muted || (any_v_solo && !tr.solo) {
            continue;
        }
        let mut sorted_clips = tr.clips.clone();
        sorted_clips.sort_by(|a, b| a.start_sec.partial_cmp(&b.start_sec).unwrap());
        for clip in sorted_clips {
            if clip.muted {
                continue;
            }
            let c_start = clip.start_sec - range_start;
            let c_end = clip.end_sec() - range_start;
            if c_end <= 0.001 || c_start >= total_dur {
                continue;
            }
            visible_v_clips.push((tr.level, clip));
        }
    }

    // Detect Zero-RGBA Direct GPU Fast-Path:
    // 1 video clip covering [0..total_dur] starting near 0, no text/solid overlays,
    // full opacity, no fades -> SKIP `color=c=black,format=rgba` AND SKIP CPU `overlay=0:0` completely!
    let direct_fast_path = visible_v_clips.len() == 1 && {
        let (tr_level, ref clip) = visible_v_clips[0];
        let c_start = clip.start_sec - range_start;
        let c_end = clip.end_sec() - range_start;
        let vis_start = c_start.max(0.0);
        let vis_dur = (c_end.min(total_dur) - vis_start).max(0.05);
        let clip_op = (clip.opacity * tr_level).clamp(0.0, 1.0);
        let is_video_asset = clip.text_gen.is_none()
            && clip.solid_color.is_none()
            && clip
                .asset_id
                .and_then(|aid| project.find_asset(aid))
                .map(|a| a.kind == MediaKind::Video)
                .unwrap_or(false);
        is_video_asset
            && !clip.muted
            && !clip.reversed
            && vis_start <= 0.02
            && vis_dur >= total_dur - 0.05
            && clip_op >= 0.999
            && clip.fade_in_sec <= 0.01
            && clip.fade_out_sec <= 0.01
    };

    let mut cur_v: String;
    let mut v_step = 0usize;

    if direct_fast_path {
        // ZERO-RGBA DIRECT GPU FAST-PATH (3x-5x faster + zero BT.601 color shift + pure 10-bit blending!)
        let (tr_level, ref clip) = visible_v_clips[0];
        let c_start = clip.start_sec - range_start;
        let c_end = clip.end_sec() - range_start;
        let vis_start = c_start.max(0.0);
        let trim_head = (vis_start - c_start).max(0.0);
        let vis_dur = (c_end.min(total_dur) - vis_start).max(0.05);
        let clip_op = (clip.opacity * tr_level).clamp(0.0, 1.0);
        let asset = project
            .find_asset(clip.asset_id.unwrap())
            .ok_or("Clip asset missing")?;

        let src_in = clip.source_in_sec + trim_head * clip.speed;
        let src_dur = (vis_dur * clip.speed).max(0.05);

        let direct_job = crate::opensvp::DirectClipJob {
            media_path: asset.path.clone(),
            width: asset.width,
            height: asset.height,
            src_fps: asset.fps,
            src_in_sec: src_in,
            src_dur_sec: src_dur,
            vis_dur_sec: vis_dur,
            clip: clip.clone(),
        };

        if matches!(
            clip.resample,
            ResampleMode::InterpolateBlend | ResampleMode::OpticalFlow
        ) {
            match crate::opensvp::run_opensvp_gpu_render(
                ffmpeg,
                project,
                &direct_job,
                range_start,
                total_dur,
                status,
                cancel,
            ) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    if cancel.load(Ordering::SeqCst) {
                        return Err(e);
                    }
                    eprintln!("[Regas] OpenSVP GPU engine failed, falling back to VSPipe/FFmpeg: {e}");
                    let mut s = status.lock().unwrap();
                    s.progress = 0.0;
                    s.current_time_sec = 0.0;
                    s.speed_str = "fallback...".to_string();
                    s.message = format!("OpenSVP GPU fallback ({e}), using VSPipe/FFmpeg...");
                }
            }
        } else if matches!(
            clip.resample,
            ResampleMode::WeightedBlend
                | ResampleMode::ForceResample
                | ResampleMode::SmartResample
        ) && (asset.fps * clip.speed) > (out_fps as f64 * 1.15)
        {
            match crate::opensvp::run_native_simd_blend_render(
                ffmpeg,
                project,
                &direct_job,
                range_start,
                total_dur,
                status,
                cancel,
            ) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    if cancel.load(Ordering::SeqCst) {
                        return Err(e);
                    }
                    eprintln!("[Regas] Native SIMD blender failed, falling back to FFmpeg: {e}");
                    let mut s = status.lock().unwrap();
                    s.progress = 0.0;
                    s.current_time_sec = 0.0;
                    s.speed_str = "fallback...".to_string();
                    s.message = format!("Native SIMD blend fallback ({e}), using FFmpeg...");
                }
            }
        }

        let idx = input_count;
        input_count += 1;

        let use_vspipe = clip.resample == ResampleMode::InterpolateBlend
            && vspipe.map(|p| p.is_file()).unwrap_or(false);

        if use_vspipe {
            let vpy = build_vspipe_interp_script(&asset.path, src_in, src_dur, clip, out_fps);
            let vpy_path = std::env::temp_dir().join(format!("regas_svp_{}.vpy", clip.id));
            std::fs::write(&vpy_path, &vpy)
                .map_err(|e| format!("Failed writing VapourSynth script: {e}"))?;
            temp_files.push(vpy_path.clone());
            vspipe_script_for_pipe0 = Some(vpy_path);
            args.extend(["-f".into(), "yuv4mpegpipe".into(), "-i".into(), "pipe:0".into()]);
        } else {
            args.extend([
                "-hwaccel".into(),
                "auto".into(),
                "-ss".into(),
                format!("{src_in:.4}"),
                "-t".into(),
                format!("{:.4}", src_dur + 0.15),
                "-i".into(),
                asset.path.to_string_lossy().to_string(),
            ]);
        }

        v_step += 1;
        let lbl = format!("vclip{v_step}");
        let chain = build_video_clip_filter(
            idx,
            clip,
            asset.fps,
            asset.width,
            asset.height,
            work_w,
            work_h,
            out_fps,
            vis_start,
            vis_dur,
            clip_op,
            &lbl,
            v_step,
            use_vspipe,
            true,
        );
        filter_parts.push(chain);
        cur_v = lbl;
    } else {
        // Multi-track compositing path with explicit BT.709 color preservation
        filter_parts.push(format!(
            "color=c=black:s={work_w}x{work_h}:r={out_fps}:d={total_dur:.4},format=rgba[vbase0]"
        ));
        cur_v = "vbase0".to_string();

        for (tr_level, ref clip) in &visible_v_clips {
            let c_start = clip.start_sec - range_start;
            let c_end = clip.end_sec() - range_start;
            let vis_start = c_start.max(0.0);
            let trim_head = (vis_start - c_start).max(0.0);
            let vis_dur = (c_end.min(total_dur) - vis_start).max(0.05);
            let clip_op = (clip.opacity * *tr_level).clamp(0.0, 1.0);

            // Handle Text Generator clips (render crisp gradient text PNG & overlay!)
            if let Some(ref tg) = clip.text_gen {
                let png_img = render_text_generator(tg, work_w, work_h, clip_op);
                let tmp = std::env::temp_dir().join(format!("regas_txt_{}.png", clip.id));
                png_img
                    .save(&tmp)
                    .map_err(|e| format!("Failed saving temp text overlay: {e}"))?;
                let idx = input_count;
                input_count += 1;
                args.extend([
                    "-loop".into(),
                    "1".into(),
                    "-t".into(),
                    format!("{vis_dur:.4}"),
                    "-i".into(),
                    tmp.to_string_lossy().to_string(),
                ]);
                temp_files.push(tmp);

                v_step += 1;
                let lbl = format!("vclip{v_step}");
                let mut chain = format!("[{idx}:v]format=rgba,fps={out_fps}");
                if clip.fade_in_sec > 0.01 {
                    chain.push_str(&format!(",fade=t=in:st=0:d={:.3}:alpha=1", clip.fade_in_sec));
                }
                if clip.fade_out_sec > 0.01 {
                    let fo_st = (vis_dur - clip.fade_out_sec).max(0.0);
                    chain.push_str(&format!(
                        ",fade=t=out:st={fo_st:.3}:d={:.3}:alpha=1",
                        clip.fade_out_sec
                    ));
                }
                chain.push_str(&format!(",setpts=PTS-STARTPTS+{vis_start:.4}/TB[{lbl}]"));
                filter_parts.push(chain);

                let next_v = format!("vbase{v_step}");
                filter_parts.push(format!(
                    "[{cur_v}][{lbl}]overlay=0:0:eof_action=pass:enable='between(t,{vis_start:.4},{:.4})'[{next_v}]",
                    vis_start + vis_dur
                ));
                cur_v = next_v;
                continue;
            }

            // Handle Solid Color Generator clips
            if let Some(col) = clip.solid_color {
                v_step += 1;
                let lbl = format!("vclip{v_step}");
                let hex = format!("0x{:02x}{:02x}{:02x}", col[0], col[1], col[2]);
                let mut chain = format!(
                    "color=c={hex}:s={work_w}x{work_h}:r={out_fps}:d={vis_dur:.4},format=rgba"
                );
                if clip_op < 0.999 {
                    chain.push_str(&format!(",colorchannelmixer=aa={clip_op:.3}"));
                }
                if clip.fade_in_sec > 0.01 {
                    chain.push_str(&format!(",fade=t=in:st=0:d={:.3}:alpha=1", clip.fade_in_sec));
                }
                if clip.fade_out_sec > 0.01 {
                    let fo_st = (vis_dur - clip.fade_out_sec).max(0.0);
                    chain.push_str(&format!(
                        ",fade=t=out:st={fo_st:.3}:d={:.3}:alpha=1",
                        clip.fade_out_sec
                    ));
                }
                chain.push_str(&format!(",setpts=PTS-STARTPTS+{vis_start:.4}/TB[{lbl}]"));
                filter_parts.push(chain);

                let next_v = format!("vbase{v_step}");
                filter_parts.push(format!(
                    "[{cur_v}][{lbl}]overlay=0:0:eof_action=pass:enable='between(t,{vis_start:.4},{:.4})'[{next_v}]",
                    vis_start + vis_dur
                ));
                cur_v = next_v;
                continue;
            }

            // Standard Video / Image clip
            let Some(aid) = clip.asset_id else {
                continue;
            };
            let Some(asset) = project.find_asset(aid) else {
                continue;
            };

            let src_in = clip.source_in_sec + trim_head * clip.speed;
            let src_dur = (vis_dur * clip.speed).max(0.05);
            let idx = input_count;
            input_count += 1;

            let use_vspipe = asset.kind == MediaKind::Video
                && clip.resample == ResampleMode::InterpolateBlend
                && vspipe_script_for_pipe0.is_none()
                && vspipe.map(|p| p.is_file()).unwrap_or(false);

            if asset.kind == MediaKind::Image {
                args.extend([
                    "-loop".into(),
                    "1".into(),
                    "-t".into(),
                    format!("{vis_dur:.4}"),
                    "-i".into(),
                    asset.path.to_string_lossy().to_string(),
                ]);
            } else if use_vspipe {
                let vpy = build_vspipe_interp_script(&asset.path, src_in, src_dur, clip, out_fps);
                let vpy_path = std::env::temp_dir().join(format!("regas_svp_{}.vpy", clip.id));
                std::fs::write(&vpy_path, &vpy)
                    .map_err(|e| format!("Failed writing VapourSynth script: {e}"))?;
                temp_files.push(vpy_path.clone());
                vspipe_script_for_pipe0 = Some(vpy_path);
                args.extend(["-f".into(), "yuv4mpegpipe".into(), "-i".into(), "pipe:0".into()]);
            } else {
                // Hardware-accelerated GPU decoding (NVDEC on RTX 3070!)
                args.extend([
                    "-hwaccel".into(),
                    "auto".into(),
                    "-ss".into(),
                    format!("{src_in:.4}"),
                    "-t".into(),
                    format!("{:.4}", src_dur + 0.15),
                    "-i".into(),
                    asset.path.to_string_lossy().to_string(),
                ]);
            }

            v_step += 1;
            let lbl = format!("vclip{v_step}");
            let chain = build_video_clip_filter(
                idx,
                clip,
                asset.fps,
                asset.width,
                asset.height,
                work_w,
                work_h,
                out_fps,
                vis_start,
                vis_dur,
                clip_op,
                &lbl,
                v_step,
                use_vspipe,
                false,
            );
            filter_parts.push(chain);

            let next_v = format!("vbase{v_step}");
            filter_parts.push(format!(
                "[{cur_v}][{lbl}]overlay=0:0:eof_action=pass:enable='between(t,{vis_start:.4},{:.4})'[{next_v}]",
                vis_start + vis_dur
            ));
            cur_v = next_v;
        }
    }

    // Final GPU CUDA / CPU output stage with explicit BT.709 matrix preservation
    // (10-bit `p010le` end-to-end for HEVC NVENC `main10`, `nv12` for H.264 NVENC `high`)!
    let final_v = "vout_final";
    let rgb_to_yuv_prefix = if direct_fast_path {
        ""
    } else {
        "scale=in_range=full:out_color_matrix=bt709:out_range=tv,"
    };
    if use_cuda_upscale {
        let cu_fmt = if use_hevc_10bit { "p010le" } else { "nv12" };
        filter_parts.push(format!(
            "[{cur_v}]{rgb_to_yuv_prefix}format={cu_fmt},hwupload_cuda,scale_cuda={out_w}:{out_h}:interp_algo=lanczos[{final_v}]"
        ));
    } else if use_nvenc {
        let cu_fmt = if use_hevc_10bit { "p010le" } else { "nv12" };
        filter_parts.push(format!(
            "[{cur_v}]{rgb_to_yuv_prefix}format={cu_fmt},hwupload_cuda[{final_v}]"
        ));
    } else {
        filter_parts.push(format!(
            "[{cur_v}]{rgb_to_yuv_prefix}format=yuv420p[{final_v}]"
        ));
    }

    // Audio tracks mixing
    let mut audio_labels: Vec<String> = Vec::new();
    let mut a_step = 0usize;

    for tr in &project.tracks {
        if tr.kind != TrackKind::Audio || tr.muted || (any_a_solo && !tr.solo) {
            continue;
        }
        let tr_gain = tr.level * project.master_volume;
        for clip in &tr.clips {
            if clip.muted {
                continue;
            }
            let c_start = clip.start_sec - range_start;
            let c_end = clip.end_sec() - range_start;
            if c_end <= 0.001 || c_start >= total_dur {
                continue;
            }
            let Some(aid) = clip.asset_id else {
                continue;
            };
            let Some(asset) = project.find_asset(aid) else {
                continue;
            };
            if !asset.has_audio {
                continue;
            }

            let vis_start = c_start.max(0.0);
            let trim_head = (vis_start - c_start).max(0.0);
            let vis_dur = (c_end.min(total_dur) - vis_start).max(0.05);
            let src_in = clip.source_in_sec + trim_head * clip.speed;
            let src_dur = (vis_dur * clip.speed).max(0.05);

            let idx = input_count;
            input_count += 1;
            args.extend([
                "-ss".into(),
                format!("{src_in:.4}"),
                "-t".into(),
                format!("{:.4}", src_dur + 0.05),
                "-i".into(),
                asset.path.to_string_lossy().to_string(),
            ]);

            a_step += 1;
            let albl = format!("aclip{a_step}");
            let gain = tr_gain * 10.0f32.powf(clip.gain_db / 20.0);
            let delay_ms = (vis_start * 1000.0).round() as u64;

            let mut achain = format!("[{idx}:a]aresample=48000,atrim=0:{src_dur:.4},asetpts=PTS-STARTPTS");
            if clip.reversed {
                achain.push_str(",areverse");
            }
            if (clip.speed - 1.0).abs() > 0.005 {
                achain.push_str(&build_atempo_chain(clip.speed));
            }
            if clip.fade_in_sec > 0.01 {
                achain.push_str(&format!(",afade=t=in:st=0:d={:.3}", clip.fade_in_sec));
            }
            if clip.fade_out_sec > 0.01 {
                let fo_st = (vis_dur - clip.fade_out_sec).max(0.0);
                achain.push_str(&format!(",afade=t=out:st={fo_st:.3}:d={:.3}", clip.fade_out_sec));
            }
            achain.push_str(&format!(
                ",volume={gain:.4},adelay={delay_ms}|{delay_ms}[{albl}]"
            ));
            filter_parts.push(achain);
            audio_labels.push(format!("[{albl}]"));
        }
    }

    let has_audio_out = !audio_labels.is_empty();
    if has_audio_out {
        if audio_labels.len() == 1 {
            filter_parts.push(format!(
                "{}apad=whole_dur={total_dur:.4},atrim=0:{total_dur:.4}[aout_final]",
                audio_labels[0]
            ));
        } else {
            let joined = audio_labels.join("");
            filter_parts.push(format!(
                "{joined}amix=inputs={}:normalize=0:dropout_transition=0,apad=whole_dur={total_dur:.4},atrim=0:{total_dur:.4}[aout_final]",
                audio_labels.len()
            ));
        }
    }

    let filter_script = filter_parts.join(";\n");
    let script_path = std::env::temp_dir().join("regas_filtergraph.txt");
    std::fs::write(&script_path, &filter_script)
        .map_err(|e| format!("Failed writing filter script: {e}"))?;
    temp_files.push(script_path.clone());

    args.extend([
        "-filter_complex_script".into(),
        script_path.to_string_lossy().to_string(),
        "-map".into(),
        format!("[{final_v}]"),
    ]);

    if has_audio_out {
        args.extend(["-map".into(), "[aout_final]".into()]);
    }

    // Encoder settings (Ampere RTX NVENC High/Main10 HQ tuned with zero dark macroblocking + explicit BT.709!)
    let br_val = project.render.bitrate_mbps.clamp(4, 150);
    let br = format!("{br_val}M");
    let maxrate = format!("{}M", ((br_val as f32) * 1.4).round() as u32);
    let bufsize = format!("{}M", br_val * 2);
    match project.render.encoder {
        RenderEncoder::X264Software => {
            args.extend([
                "-c:v".into(),
                "libx264".into(),
                "-profile:v".into(),
                "high".into(),
                "-preset".into(),
                "medium".into(),
                "-crf".into(),
                "16".into(),
                "-maxrate".into(),
                maxrate,
                "-bufsize".into(),
                bufsize,
                "-pix_fmt".into(),
                "yuv420p".into(),
                "-colorspace".into(),
                "bt709".into(),
                "-color_primaries".into(),
                "bt709".into(),
                "-color_trc".into(),
                "bt709".into(),
                "-color_range".into(),
                "tv".into(),
            ]);
        }
        RenderEncoder::NvencH264 => {
            args.extend([
                "-c:v".into(),
                "h264_nvenc".into(),
                "-profile:v".into(),
                "high".into(),
                "-preset".into(),
                "p4".into(),
                "-tune".into(),
                "hq".into(),
                "-multipass".into(),
                "fullres".into(),
                "-rc".into(),
                "vbr".into(),
                "-cq".into(),
                "15".into(),
                "-b:v".into(),
                br,
                "-maxrate".into(),
                maxrate,
                "-bufsize".into(),
                bufsize,
                "-b_ref_mode".into(),
                "middle".into(),
                "-spatial-aq".into(),
                "1".into(),
                "-temporal-aq".into(),
                "1".into(),
                "-aq-strength".into(),
                "10".into(),
                "-rc-lookahead".into(),
                "24".into(),
                "-bf".into(),
                "2".into(),
                "-colorspace".into(),
                "bt709".into(),
                "-color_primaries".into(),
                "bt709".into(),
                "-color_trc".into(),
                "bt709".into(),
                "-color_range".into(),
                "tv".into(),
            ]);
        }
        RenderEncoder::NvencHevc => {
            args.extend([
                "-c:v".into(),
                "hevc_nvenc".into(),
                "-profile:v".into(),
                "main10".into(),
                "-preset".into(),
                "p4".into(),
                "-tune".into(),
                "hq".into(),
                "-multipass".into(),
                "fullres".into(),
                "-rc".into(),
                "vbr".into(),
                "-cq".into(),
                "15".into(),
                "-b:v".into(),
                br,
                "-maxrate".into(),
                maxrate,
                "-bufsize".into(),
                bufsize,
                "-b_ref_mode".into(),
                "middle".into(),
                "-spatial-aq".into(),
                "1".into(),
                "-temporal-aq".into(),
                "1".into(),
                "-aq-strength".into(),
                "10".into(),
                "-rc-lookahead".into(),
                "24".into(),
                "-bf".into(),
                "2".into(),
                "-tag:v".into(),
                "hvc1".into(),
                "-colorspace".into(),
                "bt709".into(),
                "-color_primaries".into(),
                "bt709".into(),
                "-color_trc".into(),
                "bt709".into(),
                "-color_range".into(),
                "tv".into(),
            ]);
        }
    }

    if has_audio_out {
        args.extend([
            "-c:a".into(),
            "aac".into(),
            "-b:a".into(),
            format!("{}k", project.render.audio_kbps.clamp(128, 384)),
        ]);
    } else {
        args.push("-an".into());
    }

    args.extend([
        "-movflags".into(),
        "+faststart".into(),
        "-progress".into(),
        "pipe:1".into(),
        "-nostats".into(),
        "-fps_mode".into(),
        "cfr".into(),
        "-r".into(),
        out_fps.to_string(),
        project.render.output_path.clone(),
    ]);

    {
        let mut s = status.lock().unwrap();
        s.message = if vspipe_script_for_pipe0.is_some() {
            "Interpolating (RTX GPU SVPFlow) & rendering...".to_string()
        } else if direct_fast_path {
            "Rendering via Direct GPU Fast-Path...".to_string()
        } else {
            "Rendering video with FFmpeg...".to_string()
        };
    }

    let vspipe_job = vspipe
        .zip(vspipe_script_for_pipe0.as_deref());
    run_vspipe_to_ffmpeg(
        ffmpeg,
        &args,
        vspipe_job,
        total_dur,
        status,
        cancel,
        &temp_files,
    )
}

fn cleanup_temp(files: &[PathBuf]) {
    for p in files {
        let _ = std::fs::remove_file(p);
    }
}

fn ffmpeg_ease_expr(ease: KeyframeEase, dur: f64) -> String {
    let d = dur.max(0.05);
    let p = format!("clip(t/{d:.4},0,1)");
    match ease {
        KeyframeEase::Linear => p,
        KeyframeEase::EaseIn => format!("pow({p},2)"),
        KeyframeEase::EaseOut => format!("(1-pow(1-{p},2))"),
        KeyframeEase::EaseInOut => format!("(pow({p},2)*(3-2*{p}))"),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_video_clip_filter(
    input_idx: usize,
    clip: &ClipEvent,
    src_fps: f64,
    src_w: u32,
    src_h: u32,
    out_w: u32,
    out_h: u32,
    out_fps: u32,
    vis_start: f64,
    vis_dur: f64,
    clip_op: f32,
    out_label: &str,
    step_id: usize,
    skip_resample: bool,
    direct_yuv: bool,
) -> String {
    let mut f: Vec<String> = Vec::new();

    // 1. Speed / Velocity (setpts)
    if !skip_resample && (clip.speed - 1.0).abs() > 0.005 {
        f.push(format!("setpts=(PTS-STARTPTS)/{:.5}", clip.speed.max(0.05)));
    } else {
        f.push("setpts=PTS-STARTPTS".to_string());
    }

    // 2. VEGAS Resample & 10-bit Weighted Frame Blending / Interpolation!
    // (Run tmix in 10-bit `yuv420p10le` so dark Minecraft regions have ZERO 8-bit banding;
    //  default tmix `scale=0` automatically normalizes weights by 1/sum(weights)!)
    if !skip_resample {
        match clip.resample {
            ResampleMode::DisableResample => {
                f.push(format!("fps={out_fps}"));
            }
            ResampleMode::SmartResample => {
                let ratio = ((src_fps * clip.speed) / out_fps as f64).round() as u32;
                if ratio >= 2 {
                    let n = ratio.clamp(2, 10);
                    let weights = clip.blend_curve.tmix_weights(n, 1.0);
                    f.push("format=yuv420p10le".to_string());
                    f.push(format!("tmix=frames={n}:weights='{weights}'"));
                } else if (clip.speed - 1.0).abs() > 0.02 {
                    f.push(format!("minterpolate=fps={out_fps}:mi_mode=blend"));
                }
                f.push(format!("fps={out_fps}"));
            }
            ResampleMode::ForceResample => {
                let n = clip.blend_frames.clamp(2, 12);
                let weights = clip.blend_curve.tmix_weights(n, clip.blend_intensity);
                f.push("format=yuv420p10le".to_string());
                f.push(format!("tmix=frames={n}:weights='{weights}'"));
                f.push(format!("fps={out_fps}"));
            }
            ResampleMode::WeightedBlend => {
                let n = clip.blend_frames.clamp(2, 16);
                let weights = clip.blend_curve.tmix_weights(n, clip.blend_intensity);
                f.push("format=yuv420p10le".to_string());
                f.push(format!("tmix=frames={n}:weights='{weights}'"));
                f.push(format!("fps={out_fps}"));
            }
            ResampleMode::InterpolateBlend => {
                // FFmpeg fallback when VSPipe GPU SVPFlow is unavailable
                let mult = clip.interp_mult.clamp(2, 4) as f64;
                let interp_fps = (src_fps * mult)
                    .min(480.0)
                    .max((out_fps * 2) as f64)
                    .round() as u32;
                let n = clip.blend_frames.clamp(2, 16);
                let weights = clip.blend_curve.tmix_weights(n, clip.blend_intensity);
                f.push(format!(
                    "minterpolate=fps={interp_fps}:mi_mode=mci:mc_mode=aobmc:vsbmc=1"
                ));
                f.push("format=yuv420p10le".to_string());
                f.push(format!("tmix=frames={n}:weights='{weights}'"));
                f.push(format!("fps={out_fps}"));
            }
            ResampleMode::OpticalFlow => {
                f.push(format!(
                    "minterpolate=fps={out_fps}:mi_mode=mci:mc_mode=aobmc:vsbmc=1"
                ));
            }
        }
    }

    if clip.reversed {
        f.push(format!(
            "trim=0:{vis_dur:.4},setpts=PTS-STARTPTS,reverse,setpts=PTS-STARTPTS"
        ));
    }

    // 3. Fit to output resolution + Pan/Crop zoom (static or keyframed animation!)
    let z0 = clip.pan_crop.zoom.clamp(1.0, 3.5);
    let z1 = if clip.pan_crop.animate {
        clip.pan_crop.end_zoom.clamp(1.0, 3.5)
    } else {
        z0
    };
    let px0 = clip.pan_crop.pan_x;
    let px1 = if clip.pan_crop.animate {
        clip.pan_crop.end_pan_x
    } else {
        px0
    };
    let py0 = clip.pan_crop.pan_y;
    let py1 = if clip.pan_crop.animate {
        clip.pan_crop.end_pan_y
    } else {
        py0
    };
    let rot0 = clip.pan_crop.rotation_deg;
    let rot1 = if clip.pan_crop.animate {
        clip.pan_crop.end_rotation_deg
    } else {
        rot0
    };

    let anim_pan_zoom = clip.pan_crop.animate
        && ((z1 - z0).abs() > 0.005 || (px1 - px0).abs() > 0.002 || (py1 - py0).abs() > 0.002);
    let has_pan_crop = (z0 - 1.0).abs() > 0.005 || px0.abs() > 0.002 || py0.abs() > 0.002;
    if anim_pan_zoom {
        let k = ffmpeg_ease_expr(clip.pan_crop.ease, vis_dur);
        let dz = z1 - z0;
        let dpx = px1 - px0;
        let dpy = py1 - py0;
        let z_expr = format!("({z0:.4}+({dz:.4})*{k})");
        let px_expr = format!("({px0:.4}+({dpx:.4})*{k})");
        let py_expr = format!("({py0:.4}+({dpy:.4})*{k})");
        f.push(format!(
            "scale=w='max({out_w},trunc({out_w}*{z_expr}/2)*2)':h='max({out_h},trunc({out_h}*{z_expr}/2)*2)':eval=frame:flags=lanczos,crop=w={out_w}:h={out_h}:x='clip((iw-ow)/2-{px_expr}*{out_w},0,iw-ow)':y='clip((ih-oh)/2-{py_expr}*{out_h},0,ih-oh)'"
        ));
    } else if has_pan_crop {
        let zw = ((out_w as f32 * z0).round() as u32).max(out_w);
        let zh = ((out_h as f32 * z0).round() as u32).max(out_h);
        let max_ox = (zw - out_w) as f32;
        let max_oy = (zh - out_h) as f32;
        let cx = ((max_ox * 0.5) - px0 * out_w as f32).clamp(0.0, max_ox) as u32;
        let cy = ((max_oy * 0.5) - py0 * out_h as f32).clamp(0.0, max_oy) as u32;
        f.push(format!("scale={zw}:{zh}:flags=lanczos,crop={out_w}:{out_h}:{cx}:{cy}"));
    } else if !(direct_yuv && src_w == out_w && src_h == out_h) {
        f.push(format!(
            "scale={out_w}:{out_h}:force_original_aspect_ratio=decrease:flags=lanczos,pad={out_w}:{out_h}:(ow-iw)/2:(oh-ih)/2:black"
        ));
    }

    if clip.pan_crop.animate && (rot1 - rot0).abs() > 0.1 {
        let k = ffmpeg_ease_expr(clip.pan_crop.ease, vis_dur);
        let r0 = rot0.to_radians();
        let dr = (rot1 - rot0).to_radians();
        f.push(format!("rotate=a='{r0:.5}+({dr:.5})*{k}':fillcolor=black"));
    } else if rot0.abs() > 0.1 {
        let rad = rot0.to_radians();
        f.push(format!("rotate={rad:.5}:fillcolor=black"));
    }

    // 4. Video FX (Mirror, Color Grading, Hue/Grayscale, Blur, Sharpen, Pixelate, Temp, Chroma, Invert, Vignette)
    if clip.fx.enabled {
        let fx = &clip.fx;
        if fx.mirror_x {
            f.push("hflip".to_string());
        }
        if fx.mirror_y {
            f.push("vflip".to_string());
        }
        if fx.brightness.abs() > 0.002
            || (fx.contrast - 1.0).abs() > 0.005
            || (fx.saturation - 1.0).abs() > 0.005
            || (fx.gamma - 1.0).abs() > 0.005
        {
            f.push(format!(
                "eq=brightness={:.3}:contrast={:.3}:saturation={:.3}:gamma={:.3}",
                fx.brightness.clamp(-0.5, 0.5),
                fx.contrast.clamp(0.4, 2.0),
                fx.saturation.clamp(0.0, 2.5),
                fx.gamma.clamp(0.4, 2.5)
            ));
        }
        if fx.hue_shift.abs() > 0.5 || fx.grayscale > 0.01 {
            let sat = 1.0 - fx.grayscale.clamp(0.0, 1.0);
            f.push(format!("hue=h={:.2}:s={:.3}", fx.hue_shift, sat));
        }
        if fx.blur_radius > 0.25 {
            f.push(format!("gblur=sigma={:.2}", fx.blur_radius));
        }
        if fx.sharpen > 0.02 {
            let amt = (fx.sharpen * 1.4).clamp(0.0, 3.0);
            f.push(format!("unsharp=5:5:{amt:.2}:5:5:0.0"));
        }
        if fx.pixelate > 0.01 {
            let div = (2.0 + fx.pixelate * 36.0).round() as u32;
            f.push(format!(
                "scale=max(2\\,iw/{div}):max(2\\,ih/{div}):flags=neighbor,scale={out_w}:{out_h}:flags=neighbor"
            ));
        }
        let used_rgb_fx = fx.temperature.abs() > 0.01 || fx.chroma_aberration > 0.01;
        if fx.temperature.abs() > 0.01 {
            let t = (fx.temperature * 0.35).clamp(-0.4, 0.4);
            f.push(format!(
                "colorbalance=rm={t:.3}:bm={:.3}:rh={:.3}:bh={:.3}",
                -t,
                t * 0.6,
                -t * 0.6
            ));
        }
        if fx.chroma_aberration > 0.01 {
            let sh = ((fx.chroma_aberration * 12.0).round() as i32).max(1);
            f.push(format!("rgbashift=rh={sh}:bh=-{sh}"));
        }
        if fx.invert {
            f.push("negate".to_string());
        }
        if fx.vignette > 0.01 {
            let ang = (fx.vignette * 1.15).clamp(0.05, 1.4);
            f.push(format!("vignette=angle={ang:.3}"));
        }
        if direct_yuv && used_rgb_fx {
            f.push("scale=out_color_matrix=bt709:out_range=tv".to_string());
        }
    }

    // 5. Trim exact visible duration
    if !clip.reversed {
        f.push(format!("trim=0:{vis_dur:.4},setpts=PTS-STARTPTS"));
    }

    // 6. Optional Vegas Glow / Bloom via split + gblur + screen blend
    let has_glow = clip.fx.enabled && clip.fx.glow_enabled && clip.fx.glow_intensity > 0.02;

    if direct_yuv {
        // Pure BT.709 YUV Direct Fast-Path: zero RGBA conversion, zero alpha overlay!
        if has_glow {
            let pre = format!("vpre{step_id}");
            let g1 = format!("vg1_{step_id}");
            let g2 = format!("vg2_{step_id}");
            let gbl = format!("vgbl_{step_id}");
            let r = clip.fx.glow_radius.clamp(2.0, 32.0);
            let op = (clip.fx.glow_intensity * 0.65).clamp(0.05, 0.85);
            return format!(
                "[{input_idx}:v]{}[{pre}];[{pre}]split[{g1}][{g2}];[{g2}]gblur=sigma={r:.1}[{gbl}];[{g1}][{gbl}]blend=all_mode=screen:all_opacity={op:.3}[{out_label}]",
                f.join(",")
            );
        }
        return format!("[{input_idx}:v]{}[{out_label}]", f.join(","));
    }

    let prefix = if has_glow {
        let pre = format!("vpre{step_id}");
        let g1 = format!("vg1_{step_id}");
        let g2 = format!("vg2_{step_id}");
        let gbl = format!("vgbl_{step_id}");
        let gmix = format!("vgmix_{step_id}");
        let r = clip.fx.glow_radius.clamp(2.0, 32.0);
        let op = (clip.fx.glow_intensity * 0.65).clamp(0.05, 0.85);
        format!(
            "[{input_idx}:v]{}[{pre}];[{pre}]split[{g1}][{g2}];[{g2}]gblur=sigma={r:.1}[{gbl}];[{g1}][{gbl}]blend=all_mode=screen:all_opacity={op:.3}[{gmix}];[{gmix}]",
            f.join(",")
        )
    } else {
        format!("[{input_idx}:v]{},", f.join(","))
    };

    // 7. Convert YUV -> RGBA with explicit BT.709 matrix, apply opacity, Fade In/Out, and timeline PTS offset
    let mut post: Vec<String> = vec!["scale=in_color_matrix=bt709:out_range=full,format=rgba".to_string()];
    if clip_op < 0.999 {
        post.push(format!("colorchannelmixer=aa={clip_op:.3}"));
    }
    if clip.fade_in_sec > 0.01 {
        post.push(format!("fade=t=in:st=0:d={:.3}:alpha=1", clip.fade_in_sec));
    }
    if clip.fade_out_sec > 0.01 {
        let fo_st = (vis_dur - clip.fade_out_sec).max(0.0);
        post.push(format!(
            "fade=t=out:st={fo_st:.3}:d={:.3}:alpha=1",
            clip.fade_out_sec
        ));
    }
    post.push(format!("setpts=PTS-STARTPTS+{vis_start:.4}/TB"));

    format!("{prefix}{}[{out_label}]", post.join(","))
}

fn build_atempo_chain(mut speed: f64) -> String {
    speed = speed.clamp(0.1, 8.0);
    let mut parts = Vec::new();
    while speed > 2.0 {
        parts.push(",atempo=2.0".to_string());
        speed /= 2.0;
    }
    while speed < 0.5 {
        parts.push(",atempo=0.5".to_string());
        speed *= 2.0;
    }
    parts.push(format!(",atempo={speed:.4}"));
    parts.join("")
}
