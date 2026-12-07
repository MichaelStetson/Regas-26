use crate::ffmpeg::RenderStatus;
use crate::model::{
    BlendWeightCurve, ClipEvent, KeyframeEase, RegasProject, RenderEncoder, TrackKind,
};
use rayon::prelude::*;
use std::collections::VecDeque;
use std::ffi::{c_void, CStr, CString};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::Instant;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const WEIGHT_SHIFT: u32 = 15;
const WEIGHT_SCALE: u32 = 1 << WEIGHT_SHIFT;
const WEIGHT_HALF: u32 = 1 << (WEIGHT_SHIFT - 1);

/// Self-contained description of a single direct video clip ready for in-process
/// GPU OpenSVP interpolation or native Rayon/AVX2 frame-blending.
#[derive(Debug, Clone)]
pub struct DirectClipJob {
    pub media_path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub src_fps: f64,
    pub src_in_sec: f64,
    pub src_dur_sec: f64,
    pub vis_dur_sec: f64,
    pub clip: ClipEvent,
}

// =========================================================================
// WINDOWS POWER THROTTLING DISABLE (KEEP RENDER THREADS ON P-CORES!)
// =========================================================================

#[cfg(windows)]
fn disable_power_throttling() {
    #[repr(C)]
    struct ProcessPowerThrottlingState {
        version: u32,
        control_mask: u32,
        state_mask: u32,
    }

    const PROCESS_POWER_THROTTLING_CURRENT_VERSION: u32 = 1;
    const PROCESS_POWER_THROTTLING_EXECUTION_SPEED: u32 = 0x1;
    const PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION: u32 = 0x4;
    const PROCESS_INFORMATION_CLASS_POWER_THROTTLING: u32 = 4;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn SetProcessInformation(
            h_process: *mut c_void,
            process_information_class: u32,
            process_information: *const c_void,
            process_information_size: u32,
        ) -> i32;
    }

    let state = ProcessPowerThrottlingState {
        version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        control_mask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED
            | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
        state_mask: 0,
    };
    unsafe {
        let _ = SetProcessInformation(
            GetCurrentProcess(),
            PROCESS_INFORMATION_CLASS_POWER_THROTTLING,
            (&state as *const ProcessPowerThrottlingState).cast(),
            std::mem::size_of::<ProcessPowerThrottlingState>() as u32,
        );
    }
}

#[cfg(not(windows))]
fn disable_power_throttling() {}

fn hidden_cmd(program: &Path) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

// =========================================================================
// RAII GUARDS (ZERO LEAKED FFMPEG PROCESSES, TEMP FILES, OR OPENSVP VRAM)
// =========================================================================

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Mirror of `open_svpflow::VideoInfo` (`#[repr(C)]`) so we can construct and inspect it
/// regardless of private field visibility in `svpflow-capi`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
struct OsvpVideoInfo {
    format: i32,
    width: i32,
    height: i32,
    fps_num: i64,
    fps_den: i64,
    num_frames: i32,
}

const _: () = assert!(
    std::mem::size_of::<OsvpVideoInfo>() == std::mem::size_of::<open_svpflow::VideoInfo>()
);

struct OsvpContext(*mut open_svpflow::Context);

unsafe impl Send for OsvpContext {}
unsafe impl Sync for OsvpContext {}

impl Drop for OsvpContext {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { open_svpflow::osvp_destroy(self.0) };
        }
    }
}

/// Holds an `Arc<OsvpContext>` so every `osvp_clip_free` is guaranteed to execute
/// before `osvp_destroy`, even on early error returns or cancellation.
struct OsvpClip {
    ptr: *mut open_svpflow::Clip,
    _ctx: Arc<OsvpContext>,
}

impl Drop for OsvpClip {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { open_svpflow::osvp_clip_free(self.ptr) };
        }
    }
}

fn last_osvp_error() -> String {
    let ptr = open_svpflow::osvp_error();
    if ptr.is_null() {
        return "unknown OpenSVP error".to_string();
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .trim()
        .to_string()
}

fn find_opensvp_plugin_dir() -> Option<CString> {
    #[cfg(windows)]
    let lib_name = "svpflow1_vs.dll";
    #[cfg(target_os = "macos")]
    let lib_name = "libsvpflow1_vs.dylib";
    #[cfg(not(any(windows, target_os = "macos")))]
    let lib_name = "libsvpflow1_vs.so";

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.to_path_buf());
            candidates.push(dir.join("plugins"));
            candidates.push(dir.join("bin"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.clone());
        candidates.push(cwd.join("plugins"));
    }

    for dir in candidates {
        if dir.join(lib_name).is_file() {
            if let Ok(c) = CString::new(dir.to_string_lossy().as_bytes()) {
                return Some(c);
            }
        }
    }
    None
}

// =========================================================================
// ASYNC NVDEC DECODER + SLIDING-WINDOW RING CACHE (ZERO RE-SEEKING!)
// =========================================================================

struct FrameSourceState {
    frames: VecDeque<(i32, Arc<Vec<u8>>)>,
    free_pool: Vec<Vec<u8>>,
    next_decode_idx: i32,
    max_requested_idx: i32,
    eof: bool,
    error: Option<String>,
    cancelled: bool,
}

struct FrameSourceShared {
    width: usize,
    height: usize,
    frame_bytes: usize,
    max_cache: usize,
    keep_behind: i32,
    lookahead_ahead: i32,
    state: Mutex<FrameSourceState>,
    cvar: Condvar,
    cancel: Arc<AtomicBool>,
}

impl FrameSourceShared {
    fn get_frame(&self, requested_n: i32) -> Result<Arc<Vec<u8>>, String> {
        let n = requested_n.max(0);
        let mut st = self.state.lock().unwrap();
        if self.cancel.load(Ordering::Relaxed) || st.cancelled {
            return Err("Render cancelled by user".to_string());
        }
        if n > st.max_requested_idx {
            st.max_requested_idx = n;
            self.cvar.notify_all();
        }
        while !st.cancelled
            && !st.eof
            && st.error.is_none()
            && st.next_decode_idx <= n
        {
            if self.cancel.load(Ordering::Relaxed) {
                st.cancelled = true;
                self.cvar.notify_all();
                return Err("Render cancelled by user".to_string());
            }
            st = self.cvar.wait(st).unwrap();
        }
        if st.cancelled || self.cancel.load(Ordering::Relaxed) {
            return Err("Render cancelled by user".to_string());
        }
        if let Some(ref err) = st.error {
            return Err(err.clone());
        }
        let Some(&(first_idx, _)) = st.frames.front() else {
            return Err("Decoder produced no video frames".to_string());
        };
        let last_idx = st.frames.back().map(|(i, _)| *i).unwrap_or(first_idx);
        let clamped = n.clamp(first_idx, last_idx);
        let pos = (clamped - first_idx) as usize;
        Ok(Arc::clone(&st.frames[pos].1))
    }

    fn signal_stop(&self) {
        let mut st = self.state.lock().unwrap();
        st.cancelled = true;
        self.cvar.notify_all();
    }
}

struct AsyncFrameDecoder {
    shared: Arc<FrameSourceShared>,
    child_kill: Arc<Mutex<Option<Child>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl AsyncFrameDecoder {
    fn start(
        ffmpeg: &Path,
        media_path: &Path,
        src_w: u32,
        src_h: u32,
        w: u32,
        h: u32,
        src_in_sec: f64,
        decode_dur_sec: f64,
        min_keep_behind: usize,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Self, String> {
        let frame_bytes = (w as usize) * (h as usize) * 3 / 2;
        let vf = if w != src_w || h != src_h {
            format!("scale={w}:{h}:flags=lanczos,format=yuv420p")
        } else {
            "format=yuv420p".to_string()
        };

        // Try GPU NVDEC (`-hwaccel cuda`) first; fall back cleanly to `-hwaccel auto` if
        // codec/format is unsupported on CUDA (e.g. Hi10P, UtVideo, ProRes).
        let (child, reader, first_frame) =
            match spawn_and_probe_decoder(ffmpeg, media_path, "cuda", src_in_sec, decode_dur_sec, &vf, frame_bytes) {
                Ok(ok) => ok,
                Err(_) => spawn_and_probe_decoder(
                    ffmpeg,
                    media_path,
                    "auto",
                    src_in_sec,
                    decode_dur_sec,
                    &vf,
                    frame_bytes,
                )?,
            };

        let max_cache = (384 * 1024 * 1024 / frame_bytes.max(1)).clamp(min_keep_behind.max(48), 96);
        let keep_behind = (max_cache / 2).max(min_keep_behind.max(24)) as i32;
        let lookahead_ahead = (max_cache / 2).max(16) as i32;

        let mut initial_frames = VecDeque::with_capacity(max_cache + 2);
        initial_frames.push_back((0, Arc::new(first_frame)));

        let shared = Arc::new(FrameSourceShared {
            width: w as usize,
            height: h as usize,
            frame_bytes,
            max_cache,
            keep_behind,
            lookahead_ahead,
            state: Mutex::new(FrameSourceState {
                frames: initial_frames,
                free_pool: Vec::with_capacity(16),
                next_decode_idx: 1,
                max_requested_idx: 0,
                eof: false,
                error: None,
                cancelled: false,
            }),
            cvar: Condvar::new(),
            cancel: Arc::clone(cancel),
        });

        let child_kill = Arc::new(Mutex::new(Some(child)));
        let shared_bg = Arc::clone(&shared);
        let child_bg = Arc::clone(&child_kill);

        let thread = std::thread::spawn(move || {
            let mut reader = reader;
            loop {
                let (idx, mut buf) = {
                    let mut st = shared_bg.state.lock().unwrap();
                    while !st.cancelled
                        && !shared_bg.cancel.load(Ordering::Relaxed)
                        && st.next_decode_idx > st.max_requested_idx + shared_bg.lookahead_ahead
                    {
                        st = shared_bg.cvar.wait(st).unwrap();
                    }
                    if st.cancelled || shared_bg.cancel.load(Ordering::Relaxed) {
                        st.cancelled = true;
                        shared_bg.cvar.notify_all();
                        break;
                    }
                    let buf = st
                        .free_pool
                        .pop()
                        .unwrap_or_else(|| vec![0u8; shared_bg.frame_bytes]);
                    (st.next_decode_idx, buf)
                };

                match read_exact_frame(&mut reader, &mut buf) {
                    Ok(true) => {
                        let mut st = shared_bg.state.lock().unwrap();
                        st.frames.push_back((idx, Arc::new(buf)));
                        st.next_decode_idx = idx + 1;

                        let evict_before = st.max_requested_idx - shared_bg.keep_behind;
                        while st.frames.len() > shared_bg.max_cache
                            && st.frames.len() > 1
                            && st.frames.front().is_some_and(|(fi, _)| *fi < evict_before)
                        {
                            if let Some((_, old_arc)) = st.frames.pop_front() {
                                if let Ok(recycled) = Arc::try_unwrap(old_arc) {
                                    if st.free_pool.len() < 16 {
                                        st.free_pool.push(recycled);
                                    }
                                }
                            }
                        }
                        shared_bg.cvar.notify_all();
                    }
                    Ok(false) => {
                        let mut st = shared_bg.state.lock().unwrap();
                        st.eof = true;
                        if st.free_pool.len() < 16 {
                            st.free_pool.push(buf);
                        }
                        shared_bg.cvar.notify_all();
                        break;
                    }
                    Err(e) => {
                        let mut st = shared_bg.state.lock().unwrap();
                        if !st.cancelled && !shared_bg.cancel.load(Ordering::Relaxed) {
                            st.error = Some(format!("FFmpeg decode read failed: {e}"));
                        }
                        shared_bg.cvar.notify_all();
                        break;
                    }
                }
            }

            if let Some(mut c) = child_bg.lock().unwrap().take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        });

        Ok(Self {
            shared,
            child_kill,
            thread: Some(thread),
        })
    }

    fn stop(&mut self) {
        self.shared.signal_stop();
        if let Some(mut c) = self.child_kill.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for AsyncFrameDecoder {
    fn drop(&mut self) {
        self.stop();
    }
}

fn spawn_and_probe_decoder(
    ffmpeg: &Path,
    media_path: &Path,
    hwaccel: &str,
    src_in_sec: f64,
    decode_dur_sec: f64,
    vf: &str,
    frame_bytes: usize,
) -> Result<(Child, BufReader<std::process::ChildStdout>, Vec<u8>), String> {
    let mut cmd = hidden_cmd(ffmpeg);
    cmd.args([
        "-v",
        "error",
        "-hwaccel",
        hwaccel,
        "-threads",
        "0",
        "-ss",
        &format!("{:.4}", src_in_sec.max(0.0)),
        "-t",
        &format!("{:.4}", decode_dur_sec.max(0.1)),
        "-i",
    ])
    .arg(media_path)
    .args([
        "-an",
        "-vf",
        vf,
        "-f",
        "rawvideo",
        "-pix_fmt",
        "yuv420p",
        "pipe:1",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed starting FFmpeg decoder ({hwaccel}): {e}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "FFmpeg decoder stdout unavailable".to_string())?;
    let stderr = child.stderr.take();
    let stderr_buf = Arc::new(Mutex::new(String::new()));
    if let Some(err_pipe) = stderr {
        let err_bg = Arc::clone(&stderr_buf);
        std::thread::spawn(move || {
            let mut r = BufReader::new(err_pipe);
            let mut txt = String::new();
            let _ = r.read_to_string(&mut txt);
            *err_bg.lock().unwrap() = txt;
        });
    }

    let mut reader = BufReader::with_capacity(frame_bytes.min(4 * 1024 * 1024), stdout);
    let mut first = vec![0u8; frame_bytes];
    match read_exact_frame(&mut reader, &mut first) {
        Ok(true) => Ok((child, reader, first)),
        Ok(false) => {
            let _ = child.kill();
            let _ = child.wait();
            let err_txt = stderr_buf.lock().unwrap().trim().to_string();
            Err(format!("FFmpeg decoder ({hwaccel}) produced 0 frames: {err_txt}"))
        }
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            let err_txt = stderr_buf.lock().unwrap().trim().to_string();
            Err(format!("FFmpeg decoder ({hwaccel}) probe error: {e} ({err_txt})"))
        }
    }
}

/// Reads exactly `buf.len()` bytes. Returns `Ok(true)` if a complete frame was read,
/// `Ok(false)` on clean EOF before the next frame completes, or `Err` on I/O error.
fn read_exact_frame<R: Read>(reader: &mut R, buf: &mut [u8]) -> std::io::Result<bool> {
    let mut filled = 0usize;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => return Ok(false),
            Ok(n) => filled += n,
            Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

// =========================================================================
// OPENSVP C-API CALLBACKS (ZERO-RE-SEEK SLIDING-WINDOW PLANE COPY)
// =========================================================================

unsafe extern "C" fn osvp_read_callback(
    user: *mut c_void,
    n: i32,
    planes: *const *mut u8,
    strides: *const isize,
) -> i32 {
    if user.is_null() || planes.is_null() || strides.is_null() {
        return -1;
    }
    let shared = &*user.cast::<FrameSourceShared>();
    let Ok(frame) = shared.get_frame(n) else {
        return -1;
    };

    let y_w = shared.width;
    let y_h = shared.height;
    let y_size = y_w * y_h;
    let uv_w = y_w / 2;
    let uv_h = y_h / 2;
    let uv_size = uv_w * uv_h;

    let p0 = *planes.add(0);
    let p1 = *planes.add(1);
    let p2 = *planes.add(2);
    let s0 = (*strides.add(0)).max(0) as usize;
    let s1 = (*strides.add(1)).max(0) as usize;
    let s2 = (*strides.add(2)).max(0) as usize;

    if p0.is_null() || p1.is_null() || p2.is_null() || s0 < y_w || s1 < uv_w || s2 < uv_w {
        return -1;
    }

    copy_plane_to_strided(&frame[..y_size], p0, y_w, y_h, s0);
    copy_plane_to_strided(&frame[y_size..y_size + uv_size], p1, uv_w, uv_h, s1);
    copy_plane_to_strided(
        &frame[y_size + uv_size..y_size + 2 * uv_size],
        p2,
        uv_w,
        uv_h,
        s2,
    );

    0
}

unsafe extern "C" fn osvp_release_callback(user: *mut c_void) {
    if !user.is_null() {
        drop(Arc::from_raw(user.cast::<FrameSourceShared>()));
    }
}

#[inline]
unsafe fn copy_plane_to_strided(
    src: &[u8],
    dst: *mut u8,
    row_bytes: usize,
    rows: usize,
    dst_stride: usize,
) {
    if dst_stride == row_bytes {
        std::ptr::copy_nonoverlapping(src.as_ptr(), dst, row_bytes * rows);
    } else {
        for r in 0..rows {
            std::ptr::copy_nonoverlapping(
                src.as_ptr().add(r * row_bytes),
                dst.add(r * dst_stride),
                row_bytes,
            );
        }
    }
}

#[inline]
unsafe fn copy_strided_to_packed(
    src: *const u8,
    src_stride: usize,
    dst: &mut [u8],
    row_bytes: usize,
    rows: usize,
) {
    if src_stride == row_bytes {
        std::ptr::copy_nonoverlapping(src, dst.as_mut_ptr(), row_bytes * rows);
    } else {
        for r in 0..rows {
            std::ptr::copy_nonoverlapping(
                src.add(r * src_stride),
                dst.as_mut_ptr().add(r * row_bytes),
                row_bytes,
            );
        }
    }
}

// =========================================================================
// SHARED ASYNC FFMPEG CUDA 4K LANCZOS + NVENC ENCODER PIPELINE
// =========================================================================

struct AsyncEncoder {
    frame_tx: Option<mpsc::SyncSender<Vec<u8>>>,
    free_rx: mpsc::Receiver<Vec<u8>>,
    frame_bytes: usize,
    abort_flag: Arc<AtomicBool>,
    writer_handle: Option<std::thread::JoinHandle<Result<(), String>>>,
    _filter_script_guard: TempFileGuard,
}

impl AsyncEncoder {
    fn start(
        ffmpeg: &Path,
        project: &RegasProject,
        job: &DirectClipJob,
        in_w: u32,
        in_h: u32,
        out_fps: u32,
        range_start: f64,
        total_dur: f64,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Self, String> {
        let out_w = project.render.width.max(320);
        let out_h = project.render.height.max(180);
        let frame_bytes = (in_w as usize) * (in_h as usize) * 3 / 2;

        let mut args: Vec<String> = vec![
            "-y".into(),
            "-hide_banner".into(),
            "-threads".into(),
            "0".into(),
            "-filter_threads".into(),
            "0".into(),
            "-f".into(),
            "rawvideo".into(),
            "-pix_fmt".into(),
            "yuv420p".into(),
            "-s".into(),
            format!("{in_w}x{in_h}"),
            "-r".into(),
            out_fps.to_string(),
            "-i".into(),
            "pipe:0".into(),
        ];

        let mut input_count = 1usize;
        let mut filter_parts: Vec<String> = Vec::new();

        // Optional video FX (Pan/Crop, animation, eq, hue, temp, invert, pixelate, chroma, mirror, blur, sharpen, vignette, glow) ONLY if non-default!
        let video_in_label =
            build_optional_fx_chain(&job.clip, in_w, in_h, job.vis_dur_sec, &mut filter_parts);

        // Final GPU CUDA / CPU output stage with explicit BT.709 preservation
        let final_v = "vout_final";
        let need_scale = in_w != out_w || in_h != out_h;
        match project.render.encoder {
            RenderEncoder::NvencHevc => {
                if need_scale {
                    filter_parts.push(format!(
                        "[{video_in_label}]format=p010le,hwupload_cuda,scale_cuda={out_w}:{out_h}:interp_algo=lanczos[{final_v}]"
                    ));
                } else {
                    filter_parts.push(format!(
                        "[{video_in_label}]format=p010le,hwupload_cuda[{final_v}]"
                    ));
                }
            }
            RenderEncoder::NvencH264 => {
                if need_scale {
                    filter_parts.push(format!(
                        "[{video_in_label}]format=nv12,hwupload_cuda,scale_cuda={out_w}:{out_h}:interp_algo=lanczos[{final_v}]"
                    ));
                } else {
                    filter_parts.push(format!(
                        "[{video_in_label}]format=nv12,hwupload_cuda[{final_v}]"
                    ));
                }
            }
            RenderEncoder::X264Software => {
                if need_scale {
                    filter_parts.push(format!(
                        "[{video_in_label}]scale={out_w}:{out_h}:flags=lanczos,format=yuv420p[{final_v}]"
                    ));
                } else {
                    filter_parts.push(format!("[{video_in_label}]format=yuv420p[{final_v}]"));
                }
            }
        }

        // Audio tracks mixing (exact match with ffmpeg.rs)
        let any_a_solo = project
            .tracks
            .iter()
            .any(|t| t.kind == TrackKind::Audio && t.solo);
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

                let mut achain =
                    format!("[{idx}:a]aresample=48000,atrim=0:{src_dur:.4},asetpts=PTS-STARTPTS");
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
                    achain.push_str(&format!(
                        ",afade=t=out:st={fo_st:.3}:d={:.3}",
                        clip.fade_out_sec
                    ));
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
        let script_path = std::env::temp_dir().join(format!(
            "regas_osvp_fg_{}_{}.txt",
            job.clip.id,
            std::process::id()
        ));
        std::fs::write(&script_path, &filter_script)
            .map_err(|e| format!("Failed writing encoder filter script: {e}"))?;
        let filter_script_guard = TempFileGuard(script_path.clone());

        args.extend([
            "-filter_complex_script".into(),
            script_path.to_string_lossy().to_string(),
            "-map".into(),
            format!("[{final_v}]"),
        ]);

        if has_audio_out {
            args.extend(["-map".into(), "[aout_final]".into()]);
        }

        let br_val = project.render.bitrate_mbps.clamp(4, 150);
        let br = format!("{br_val}M");
        let maxrate = format!("{}M", ((br_val as f32) * 1.4).round() as u32);
        let bufsize = format!("{}M", br_val * 2);

        match project.render.encoder {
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
                    "-split_encode_mode".into(),
                    "forced".into(),
                    "-tag:v".into(),
                    "hvc1".into(),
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
                ]);
            }
            RenderEncoder::X264Software => {
                args.extend([
                    "-c:v".into(),
                    "libx264".into(),
                    "-profile:v".into(),
                    "high".into(),
                    "-preset".into(),
                    "fast".into(),
                    "-crf".into(),
                    "16".into(),
                    "-maxrate".into(),
                    maxrate,
                    "-bufsize".into(),
                    bufsize,
                    "-pix_fmt".into(),
                    "yuv420p".into(),
                ]);
            }
        }

        args.extend([
            "-colorspace".into(),
            "bt709".into(),
            "-color_primaries".into(),
            "bt709".into(),
            "-color_trc".into(),
            "bt709".into(),
            "-color_range".into(),
            "tv".into(),
        ]);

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
            "-fps_mode".into(),
            "cfr".into(),
            "-r".into(),
            out_fps.to_string(),
            "-movflags".into(),
            "+faststart".into(),
            project.render.output_path.clone(),
        ]);

        let mut cmd = hidden_cmd(ffmpeg);
        cmd.args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed starting FFmpeg encoder: {e}"))?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| "FFmpeg encoder stdin unavailable".to_string())?;
        let stderr_buf = Arc::new(Mutex::new(String::new()));
        if let Some(err_pipe) = child.stderr.take() {
            let err_bg = Arc::clone(&stderr_buf);
            std::thread::spawn(move || {
                let mut r = BufReader::new(err_pipe);
                let mut txt = String::new();
                let _ = r.read_to_string(&mut txt);
                *err_bg.lock().unwrap() = txt;
            });
        }

        // Bounded queue of 8 frames + return buffer channel for zero-allocation steady state!
        let (frame_tx, frame_rx) = mpsc::sync_channel::<Vec<u8>>(8);
        let (free_tx, free_rx) = mpsc::sync_channel::<Vec<u8>>(10);
        let cancel_bg = Arc::clone(cancel);
        let abort_flag = Arc::new(AtomicBool::new(false));
        let abort_bg = Arc::clone(&abort_flag);

        let writer_handle = std::thread::spawn(move || {
            let mut write_err: Option<String> = None;
            while let Ok(buf) = frame_rx.recv() {
                if cancel_bg.load(Ordering::Relaxed) || abort_bg.load(Ordering::Relaxed) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("Render cancelled by user".to_string());
                }
                if let Err(e) = stdin.write_all(&buf) {
                    write_err = Some(format!("FFmpeg stdin pipe write failed: {e}"));
                    break;
                }
                let _ = free_tx.try_send(buf);
            }
            drop(stdin);

            if cancel_bg.load(Ordering::Relaxed) || abort_bg.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Render cancelled by user".to_string());
            }

            let exit = child
                .wait()
                .map_err(|e| format!("FFmpeg encoder wait error: {e}"))?;
            if !exit.success() {
                let err_tail = stderr_buf.lock().unwrap();
                let last_lines: Vec<&str> = err_tail.lines().rev().take(6).collect();
                let summary = last_lines.into_iter().rev().collect::<Vec<_>>().join(" | ");
                if let Some(we) = write_err {
                    return Err(format!("{we} ({summary})"));
                }
                return Err(format!("FFmpeg encoder failed: {summary}"));
            }
            if let Some(we) = write_err {
                return Err(we);
            }
            Ok(())
        });

        Ok(Self {
            frame_tx: Some(frame_tx),
            free_rx,
            frame_bytes,
            abort_flag,
            writer_handle: Some(writer_handle),
            _filter_script_guard: filter_script_guard,
        })
    }

    fn take_buffer(&self) -> Vec<u8> {
        self.free_rx
            .try_recv()
            .unwrap_or_else(|_| vec![0u8; self.frame_bytes])
    }

    fn send_frame(&self, buf: Vec<u8>) -> Result<(), String> {
        match self.frame_tx.as_ref() {
            Some(tx) => tx
                .send(buf)
                .map_err(|_| "FFmpeg encoder exited prematurely".to_string()),
            None => Err("FFmpeg encoder channel closed".to_string()),
        }
    }

    fn finish(mut self) -> Result<(), String> {
        self.frame_tx.take();
        if let Some(handle) = self.writer_handle.take() {
            match handle.join() {
                Ok(res) => res,
                Err(_) => Err("FFmpeg encoder thread panicked".to_string()),
            }
        } else {
            Ok(())
        }
    }

    fn abort(mut self) {
        self.abort_flag.store(true, Ordering::Relaxed);
        self.frame_tx.take();
        if let Some(handle) = self.writer_handle.take() {
            let _ = handle.join();
        }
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

/// Appends optional Pan/Crop and ClipFx stages ONLY when non-default so untouched clips
/// stream straight into `hwupload_cuda` with zero extra CPU filter overhead.
fn build_optional_fx_chain(
    clip: &ClipEvent,
    in_w: u32,
    in_h: u32,
    vis_dur: f64,
    filter_parts: &mut Vec<String>,
) -> String {
    let mut f: Vec<String> = Vec::new();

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
            "scale=w='max({in_w},trunc({in_w}*{z_expr}/2)*2)':h='max({in_h},trunc({in_h}*{z_expr}/2)*2)':eval=frame:flags=lanczos,crop=w={in_w}:h={in_h}:x='clip((iw-ow)/2-{px_expr}*{in_w},0,iw-ow)':y='clip((ih-oh)/2-{py_expr}*{in_h},0,ih-oh)'"
        ));
    } else if has_pan_crop {
        let zw = ((in_w as f32 * z0).round() as u32).max(in_w);
        let zh = ((in_h as f32 * z0).round() as u32).max(in_h);
        let max_ox = (zw - in_w) as f32;
        let max_oy = (zh - in_h) as f32;
        let cx = ((max_ox * 0.5) - px0 * in_w as f32).clamp(0.0, max_ox) as u32;
        let cy = ((max_oy * 0.5) - py0 * in_h as f32).clamp(0.0, max_oy) as u32;
        f.push(format!(
            "scale={zw}:{zh}:flags=lanczos,crop={in_w}:{in_h}:{cx}:{cy}"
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
                "scale=max(2\\,iw/{div}):max(2\\,ih/{div}):flags=neighbor,scale={in_w}:{in_h}:flags=neighbor"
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
        if used_rgb_fx {
            f.push("scale=out_color_matrix=bt709:out_range=tv".to_string());
        }
    }

    let has_glow = clip.fx.enabled && clip.fx.glow_enabled && clip.fx.glow_intensity > 0.02;

    if f.is_empty() && !has_glow {
        return "0:v".to_string();
    }

    if has_glow {
        let r = clip.fx.glow_radius.clamp(2.0, 32.0);
        let op = (clip.fx.glow_intensity * 0.65).clamp(0.05, 0.85);
        let src_lbl = if f.is_empty() {
            "0:v".to_string()
        } else {
            filter_parts.push(format!("[0:v]{}[vfx_pre]", f.join(",")));
            "vfx_pre".to_string()
        };
        filter_parts.push(format!(
            "[{src_lbl}]split[vg1][vg2];[vg2]gblur=sigma={r:.1}[vgbl];[vg1][vgbl]blend=all_mode=screen:all_opacity={op:.3}[vfx_out]"
        ));
        return "vfx_out".to_string();
    }

    filter_parts.push(format!("[0:v]{}[vfx_out]", f.join(",")));
    "vfx_out".to_string()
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

fn fps_to_rational(fps: f64) -> (i64, i64) {
    let fps = fps.clamp(1.0, 4000.0);
    let rounded = fps.round();
    if (fps - rounded).abs() < 0.01 {
        return (rounded.max(1.0) as i64, 1);
    }
    let ntsc = fps * 1001.0 / 1000.0;
    if (ntsc - ntsc.round()).abs() < 0.01 {
        return ((ntsc.round().max(1.0) as i64) * 1000, 1001);
    }
    ((fps * 1000.0).round().max(1000.0) as i64, 1000)
}

fn update_render_progress(
    status: &Arc<Mutex<RenderStatus>>,
    out_idx: usize,
    out_total: usize,
    out_fps: u32,
    total_dur: f64,
    start: Instant,
) {
    let done = (out_idx + 1).min(out_total);
    let elapsed = start.elapsed().as_secs_f64().max(0.001);
    let cur_fps = done as f64 / elapsed;
    let speed_x = cur_fps / (out_fps as f64);
    let cur_sec = (done as f64 / out_fps as f64).min(total_dur);
    let mut s = status.lock().unwrap();
    s.current_time_sec = cur_sec;
    s.progress = (done as f32 / out_total.max(1) as f32).clamp(0.0, 0.999);
    s.speed_str = format!("{speed_x:.2}x ({cur_fps:.0} fps)");
}

// =========================================================================
// ENGINE 1: IN-PROCESS OPENSVP GPU OPENCL INTERPOLATION + FUSED GPU BLEND
// =========================================================================

/// Runs in-process OpenSVP GPU OpenCL optical-flow interpolation with fused on-GPU
/// weighted frame blending (`osvp_smooth_fps_blend`), streaming only the final
/// `out_fps` YUV420p frames straight into FFmpeg CUDA Lanczos + NVENC.
pub fn run_opensvp_gpu_render(
    ffmpeg: &Path,
    project: &RegasProject,
    job: &DirectClipJob,
    range_start: f64,
    total_dur: f64,
    status: &Arc<Mutex<RenderStatus>>,
    cancel: &Arc<AtomicBool>,
) -> Result<(), String> {
    disable_power_throttling();

    let w = (job.width & !1).max(2);
    let h = (job.height & !1).max(2);
    let out_fps = project.render.fps.clamp(24, 240);
    let src_fps = job.src_fps.max(1.0);
    let speed = job.clip.speed.max(0.05);
    let eff_src_fps = src_fps * speed;
    let (fps_num, fps_den) = fps_to_rational(eff_src_fps);

    let mult = job.clip.interp_mult.clamp(2, 4);
    let fast = job.clip.svp_speed.min(3);
    let pel = if fast >= 2 { 1 } else { 2 };
    let algo = if fast >= 2 { 13 } else { 23 };
    let still_opt = if job.clip.hud_protect {
        ",still:true"
    } else {
        ""
    };
    let half_analysis = i32::from(w % 4 == 0 && h % 4 == 0 && w >= 1280);

    {
        let mut s = status.lock().unwrap();
        s.message = format!(
            "OpenSVP GPU ({mult}x interp + fused GPU blend, speed {fast})..."
        );
    }

    // Build normalized odd-length f64 weights for `osvp_smooth_fps_blend`
    let n_raw = job.clip.blend_frames.clamp(2, 31);
    let weights_f32: Vec<f32> =
        if n_raw % 2 == 0 && job.clip.blend_curve == BlendWeightCurve::Equal {
            let mut wv = vec![1.0f32; (n_raw + 1) as usize];
            wv[0] = 0.5;
            wv[n_raw as usize] = 0.5;
            wv
        } else {
            let n_odd = if n_raw % 2 == 0 {
                (n_raw + 1).min(31)
            } else {
                n_raw.clamp(3, 31)
            };
            job.clip
                .blend_curve
                .tmix_weights_vec(n_odd, job.clip.blend_intensity)
        };
    let w_sum: f64 = weights_f32.iter().map(|&v| f64::from(v.max(0.0))).sum();
    let w_norm = if w_sum > 0.0 {
        w_sum
    } else {
        weights_f32.len() as f64
    };
    let weights_f64: Vec<f64> = weights_f32
        .iter()
        .map(|&v| f64::from(v.max(0.0)) / w_norm)
        .collect();

    // Start NVDEC decoder thread with lookahead ring cache
    let pad_sec = ((weights_f64.len() as f64 / (src_fps * mult as f64)) + 0.20).max(0.20);
    let mut decoder = AsyncFrameDecoder::start(
        ffmpeg,
        &job.media_path,
        job.width,
        job.height,
        w,
        h,
        job.src_in_sec,
        job.src_dur_sec + pad_sec,
        32,
        cancel,
    )?;

    // Initialize OpenSVP context
    let plugin_dir_c = find_opensvp_plugin_dir();
    let plugin_dir_ptr = plugin_dir_c
        .as_ref()
        .map_or(std::ptr::null(), |c| c.as_ptr());
    let ctx_ptr = unsafe { open_svpflow::osvp_create(plugin_dir_ptr) };
    if ctx_ptr.is_null() {
        return Err(format!(
            "Failed initializing OpenSVP GPU engine: {}",
            last_osvp_error()
        ));
    }
    let ctx = Arc::new(OsvpContext(ctx_ptr));

    // Create OpenSVP source clip backed by our sliding-window ring cache
    let src_num_frames = ((job.src_dur_sec * src_fps).ceil() as i32 + 16).max(2);
    let src_info = OsvpVideoInfo {
        format: 0, // OSVP_YUV420P8
        width: w as i32,
        height: h as i32,
        fps_num,
        fps_den,
        num_frames: src_num_frames,
    };
    let user_ptr = Arc::into_raw(Arc::clone(&decoder.shared)) as *mut c_void;
    let src_clip_ptr = unsafe {
        open_svpflow::osvp_source(
            ctx.0,
            (&src_info as *const OsvpVideoInfo).cast::<open_svpflow::VideoInfo>(),
            osvp_read_callback,
            Some(osvp_release_callback),
            user_ptr,
        )
    };
    if src_clip_ptr.is_null() {
        unsafe { drop(Arc::from_raw(user_ptr.cast::<FrameSourceShared>())) };
        return Err(format!("OpenSVP osvp_source failed: {}", last_osvp_error()));
    }
    let src_clip = OsvpClip {
        ptr: src_clip_ptr,
        _ctx: Arc::clone(&ctx),
    };

    // Build high-speed GPU OpenSVP options
    let super_opts = CString::new(format!(
        "{{pel:{pel},gpu:1,lean:true,scale:{{up:0}},fast:{fast}}}"
    ))
    .map_err(|e| format!("Invalid super_opts: {e}"))?;
    let analyse_opts = CString::new(format!(
        "{{gpu:1,exact:false,fast:{fast},block:{{w:32,h:32,overlap:2}},main:{{search:{{coarse:{{type:2,distance:-6,bad:{{sad:2000}}}},type:2}}}}}}"
    ))
    .map_err(|e| format!("Invalid analyse_opts: {e}"))?;
    let smooth_opts = CString::new(format!(
        "{{gpuid:0,algo:{algo},fast:{fast},adaptive:true,rate:{{num:{mult},den:1,abs:false}},mask:{{cover:80,area:30,area_sharp:0.75{still_opt}}},scene:{{blend:false,mode:0,limits:{{m1:1800,m2:3600,scene:5200,zero:100,blocks:45}}}}}}"
    ))
    .map_err(|e| format!("Invalid smooth_opts: {e}"))?;

    let blend_clip_ptr = unsafe {
        open_svpflow::osvp_smooth_fps_blend(
            ctx.0,
            src_clip.ptr,
            super_opts.as_ptr(),
            analyse_opts.as_ptr(),
            smooth_opts.as_ptr(),
            half_analysis,
            weights_f64.as_ptr(),
            weights_f64.len() as i32,
            i64::from(out_fps),
            1,
            1.0,
        )
    };
    if blend_clip_ptr.is_null() {
        decoder.stop();
        return Err(format!(
            "OpenSVP SmoothFpsBlend GPU init failed: {}",
            last_osvp_error()
        ));
    }
    let blend_clip = OsvpClip {
        ptr: blend_clip_ptr,
        _ctx: Arc::clone(&ctx),
    };

    let mut out_info = OsvpVideoInfo {
        format: 0,
        width: 0,
        height: 0,
        fps_num: 0,
        fps_den: 0,
        num_frames: 0,
    };
    unsafe {
        open_svpflow::osvp_clip_info(
            blend_clip.ptr,
            (&mut out_info as *mut OsvpVideoInfo).cast::<open_svpflow::VideoInfo>(),
        );
    }

    let target_frames = (job.vis_dur_sec * out_fps as f64).round().max(1.0) as i32;
    let out_frame_count = if out_info.num_frames > 0 {
        target_frames.min(out_info.num_frames)
    } else {
        target_frames
    };
    unsafe { open_svpflow::osvp_clip_set_end(blend_clip.ptr, (out_frame_count - 1).max(0)) };

    // Start async FFmpeg CUDA Lanczos + NVENC encoder pipeline
    let encoder = AsyncEncoder::start(
        ffmpeg,
        project,
        job,
        w,
        h,
        out_fps,
        range_start,
        total_dur,
        cancel,
    )?;

    let y_w = w as usize;
    let y_h = h as usize;
    let y_size = y_w * y_h;
    let uv_w = y_w / 2;
    let uv_h = y_h / 2;
    let uv_size = uv_w * uv_h;

    let start_time = Instant::now();
    let total_usize = out_frame_count as usize;
    let mut loop_err: Option<String> = None;

    for out_idx in 0..out_frame_count {
        if cancel.load(Ordering::Relaxed) {
            loop_err = Some("Render cancelled by user".to_string());
            break;
        }

        let frame = unsafe { open_svpflow::osvp_get_frame(blend_clip.ptr, out_idx) };
        if frame.is_null() {
            let err = if cancel.load(Ordering::Relaxed) {
                "Render cancelled by user".to_string()
            } else {
                format!(
                    "OpenSVP frame {out_idx} failed: {}",
                    last_osvp_error()
                )
            };
            loop_err = Some(err);
            break;
        }

        let mut out_buf = encoder.take_buffer();
        unsafe {
            let p0 = open_svpflow::osvp_frame_data(frame, 0);
            let p1 = open_svpflow::osvp_frame_data(frame, 1);
            let p2 = open_svpflow::osvp_frame_data(frame, 2);
            let s0 = open_svpflow::osvp_frame_stride(frame, 0).max(0) as usize;
            let s1 = open_svpflow::osvp_frame_stride(frame, 1).max(0) as usize;
            let s2 = open_svpflow::osvp_frame_stride(frame, 2).max(0) as usize;

            if !p0.is_null() && !p1.is_null() && !p2.is_null() && s0 >= y_w && s1 >= uv_w && s2 >= uv_w {
                copy_strided_to_packed(p0, s0, &mut out_buf[..y_size], y_w, y_h);
                copy_strided_to_packed(p1, s1, &mut out_buf[y_size..y_size + uv_size], uv_w, uv_h);
                copy_strided_to_packed(
                    p2,
                    s2,
                    &mut out_buf[y_size + uv_size..y_size + 2 * uv_size],
                    uv_w,
                    uv_h,
                );
            }
            open_svpflow::osvp_frame_free(frame);
        }

        if let Err(e) = encoder.send_frame(out_buf) {
            loop_err = Some(e);
            break;
        }

        let idx_u = out_idx as usize;
        if idx_u % 4 == 0 || idx_u + 1 == total_usize {
            update_render_progress(status, idx_u, total_usize, out_fps, total_dur, start_time);
        }
    }

    // Wake any OpenSVP read-ahead workers BEFORE freeing clips & destroying context
    decoder.stop();
    drop(blend_clip);
    drop(src_clip);
    drop(ctx);

    if let Some(err) = loop_err {
        encoder.abort();
        return Err(err);
    }

    encoder.finish()
}

// =========================================================================
// ENGINE 2: ULTRA-FAST RAYON + AVX2 FIXED-POINT FRAME BLENDER (240->60 FPS)
// =========================================================================

fn compute_fixed_weights(curve: BlendWeightCurve, n: u32, intensity: f32) -> Vec<u32> {
    let raw = curve.tmix_weights_vec(n.clamp(2, 31), intensity);
    let sum: f64 = raw.iter().map(|&v| f64::from(v.max(0.0))).sum();
    let norm = if sum > 0.0 { sum } else { raw.len() as f64 };
    let mut weights: Vec<u32> = raw
        .iter()
        .map(|&v| ((f64::from(v.max(0.0)) / norm) * f64::from(WEIGHT_SCALE)).round() as u32)
        .collect();

    // Enforce exact sum == 32768 (1 << 15) for zero brightness drift and zero 8-bit banding!
    let cur_sum: i64 = weights.iter().map(|&w| i64::from(w)).sum();
    let diff = i64::from(WEIGHT_SCALE) - cur_sum;
    if diff != 0 && !weights.is_empty() {
        let max_idx = weights
            .iter()
            .enumerate()
            .max_by_key(|&(_, &w)| w)
            .map(|(i, _)| i)
            .unwrap_or(0);
        weights[max_idx] = (i64::from(weights[max_idx]) + diff).max(0) as u32;
    }
    weights
}

/// Blends `srcs` YUV420p frames with exact `SHIFT = 15` (`32768`) fixed-point weights
/// across all CPU cores via Rayon `par_chunks_mut(4096)` using an L1-cache-resident
/// `u32` accumulator that auto-vectorizes to AVX2 with `+ 16384 >> 15` half-up rounding.
fn blend_yuv420_fixed_simd(srcs: &[Arc<Vec<u8>>], weights: &[u32], dst: &mut [u8]) {
    const CHUNK: usize = 4096;
    dst.par_chunks_mut(CHUNK)
        .enumerate()
        .for_each(|(ci, out_chunk)| {
            let offset = ci * CHUNK;
            let len = out_chunk.len();
            let mut acc = [WEIGHT_HALF; CHUNK];
            let a = &mut acc[..len];
            for (src, &w) in srcs.iter().zip(weights.iter()) {
                if w == 0 {
                    continue;
                }
                let s = &src[offset..offset + len];
                for i in 0..len {
                    a[i] += (s[i] as u32) * w;
                }
            }
            for i in 0..len {
                out_chunk[i] = (a[i] >> WEIGHT_SHIFT) as u8;
            }
        });
}

/// Runs ultra-fast in-process NVDEC decode -> Rayon + AVX2 `SHIFT=15` fixed-point
/// weighted frame blending -> FFmpeg CUDA 4K Lanczos + NVENC encoding.
pub fn run_native_simd_blend_render(
    ffmpeg: &Path,
    project: &RegasProject,
    job: &DirectClipJob,
    range_start: f64,
    total_dur: f64,
    status: &Arc<Mutex<RenderStatus>>,
    cancel: &Arc<AtomicBool>,
) -> Result<(), String> {
    disable_power_throttling();

    let w = (job.width & !1).max(2);
    let h = (job.height & !1).max(2);
    let out_fps = project.render.fps.clamp(24, 240);
    let src_fps = job.src_fps.max(1.0);
    let speed = job.clip.speed.max(0.05);
    let ratio = (src_fps * speed) / (out_fps as f64);

    let blend_n = job.clip.blend_frames.clamp(2, 16);
    let weights = compute_fixed_weights(job.clip.blend_curve, blend_n, job.clip.blend_intensity);
    let n_usize = weights.len();

    {
        let mut s = status.lock().unwrap();
        s.message = format!(
            "Native AVX2 Frame Blending ({n_usize}f {:?} -> {out_fps}fps)...",
            job.clip.blend_curve
        );
    }

    let pad_sec = ((n_usize as f64 / src_fps) + 0.20).max(0.20);
    let mut decoder = AsyncFrameDecoder::start(
        ffmpeg,
        &job.media_path,
        job.width,
        job.height,
        w,
        h,
        job.src_in_sec,
        job.src_dur_sec + pad_sec,
        n_usize + 8,
        cancel,
    )?;

    let encoder = AsyncEncoder::start(
        ffmpeg,
        project,
        job,
        w,
        h,
        out_fps,
        range_start,
        total_dur,
        cancel,
    )?;

    let out_frame_count = (job.vis_dur_sec * out_fps as f64).round().max(1.0) as usize;
    let start_time = Instant::now();
    let mut held_frames: Vec<Arc<Vec<u8>>> = Vec::with_capacity(n_usize);
    let mut loop_err: Option<String> = None;

    for out_idx in 0..out_frame_count {
        if cancel.load(Ordering::Relaxed) {
            loop_err = Some("Render cancelled by user".to_string());
            break;
        }

        let win_start =
            (((out_idx as f64) + 0.5) * ratio - (n_usize as f64) * 0.5).round() as i32;
        held_frames.clear();
        let mut fetch_err = None;
        for k in 0..n_usize {
            let src_idx = (win_start + k as i32).max(0);
            match decoder.shared.get_frame(src_idx) {
                Ok(f) => held_frames.push(f),
                Err(e) => {
                    fetch_err = Some(e);
                    break;
                }
            }
        }
        if let Some(e) = fetch_err {
            loop_err = Some(e);
            break;
        }

        let mut out_buf = encoder.take_buffer();
        blend_yuv420_fixed_simd(&held_frames, &weights, &mut out_buf);

        if let Err(e) = encoder.send_frame(out_buf) {
            loop_err = Some(e);
            break;
        }

        if out_idx % 4 == 0 || out_idx + 1 == out_frame_count {
            update_render_progress(status, out_idx, out_frame_count, out_fps, total_dur, start_time);
        }
    }

    decoder.stop();

    if let Some(err) = loop_err {
        encoder.abort();
        return Err(err);
    }

    encoder.finish()
}
