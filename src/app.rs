use crate::audio::AudioEngine;
use crate::ffmpeg::{
    decode_audio_pcm, extract_filmstrip, spawn_probe_media, start_render_job, AsyncFrameCache,
    AsyncProbeResult, BackgroundProgress, FfmpegBins, RenderJob, SharedBgProgress,
};
use crate::fx_preview::{
    apply_live_clip_fx, blend_frames, composite_over, compute_fade_factor, render_text_generator,
};
use crate::gpu_preview::{make_paint_callback, GpuPreviewState, GpuShaderParams};
use crate::icons::{
    icon_button, icon_button_accent, icon_button_enabled, icon_button_sm, icon_text_button,
    icon_toggle, icon_toggle_sm, paint_icon, VegasIcon,
};
use crate::model::{
    apply_clip_preset, format_timecode, BlendWeightCurve, ClipEvent, KeyframeEase, Marker,
    MediaAsset, MediaKind, RegasProject, RenderEncoder, ResampleMode, Track, TrackKind,
    TransitionKind,
};
use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Vec2};
use image::{Rgba, RgbaImage};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Instant;

// === Pure Neutral VEGAS Pro 22.0 Dark Charcoal Palette (zero blue panel tint) ===
const BG_MENU: Color32 = Color32::from_rgb(31, 31, 31); // #1F1F1F
const BG_TOOLBAR: Color32 = Color32::from_rgb(38, 38, 38); // #262626
const BG_DOCK: Color32 = Color32::from_rgb(32, 32, 32); // #202020
const BG_MATTE: Color32 = Color32::from_rgb(24, 24, 24); // #181818
const BG_PREVIEW: Color32 = Color32::from_rgb(22, 22, 22); // #161616
const BG_HEADER: Color32 = Color32::from_rgb(38, 38, 38); // #262626
const BG_LANE_EVEN: Color32 = Color32::from_rgb(24, 24, 24); // #181818
const BG_LANE_ODD: Color32 = Color32::from_rgb(28, 28, 28); // #1C1C1C
const BORDER_COL: Color32 = Color32::from_rgb(52, 52, 52); // #343434
const VEGAS_BLUE: Color32 = Color32::from_rgb(26, 115, 200); // #1A73C8
const VEGAS_BLUE_BRIGHT: Color32 = Color32::from_rgb(38, 128, 235); // #2680EB
const VEGAS_PROG_BLUE: Color32 = Color32::from_rgb(26, 136, 229); // #1A88E5
const VIDEO_LAVENDER: Color32 = Color32::from_rgb(123, 110, 168); // #7B6EA8
const AUDIO_ROSE: Color32 = Color32::from_rgb(176, 114, 136); // #B07288
const AUDIO_CLIP_BG: Color32 = Color32::from_rgb(166, 107, 125); // #A66B7D
const AUDIO_CLIP_SEL: Color32 = Color32::from_rgb(196, 131, 150); // #C48396
const AUDIO_WAVE: Color32 = Color32::from_rgb(245, 221, 228); // #F5DDE4
const VIDEO_CLIP_SEL_GOLD: Color32 = Color32::from_rgb(232, 198, 53); // #E8C635
const TIMELINE_HEADER_W: f32 = 264.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LeftDockTab {
    Explorer,
    ProjectMedia,
    VideoFx,
    MediaGenerator,
    Transitions,
    ProjectNotes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MediaBinFilter {
    All,
    Video,
    Audio,
    Images,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FxCategory {
    All,
    Blend,
    Color,
    Blur,
    Creative,
    Favorites,
}

impl FxCategory {
    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Blend => "Blend",
            Self::Color => "Color",
            Self::Blur => "Blur",
            Self::Creative => "Creative",
            Self::Favorites => "Favorites",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum VideoFxPlugin {
    FrameBlending,
    ColorGrading,
    VegasGlow,
    BlurSharpen,
    CreativeGlitch,
    PanCrop,
    Presets,
}

impl VideoFxPlugin {
    fn label(self) -> &'static str {
        match self {
            Self::FrameBlending => "Frame Blending",
            Self::ColorGrading => "Color Grading",
            Self::VegasGlow => "VEGAS Glow",
            Self::BlurSharpen => "Blur & Sharpen",
            Self::CreativeGlitch => "Creative & Glitch",
            Self::PanCrop => "Pan / Crop",
            Self::Presets => "Presets",
        }
    }

    fn matches_category(self, cat: FxCategory, favs: &HashSet<VideoFxPlugin>) -> bool {
        match cat {
            FxCategory::All => true,
            FxCategory::Blend => matches!(self, Self::FrameBlending | Self::PanCrop | Self::Presets),
            FxCategory::Color => matches!(self, Self::ColorGrading | Self::Presets),
            FxCategory::Blur => matches!(self, Self::BlurSharpen | Self::VegasGlow),
            FxCategory::Creative => {
                matches!(self, Self::CreativeGlitch | Self::VegasGlow | Self::PanCrop)
            }
            FxCategory::Favorites => favs.contains(&self),
        }
    }

    fn matches_search(self, query: &str) -> bool {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return true;
        }
        let haystack = match self {
            Self::FrameBlending => {
                "frame blending resample smoothie opensvp optical flow velocity motion blur 240 60"
            }
            Self::ColorGrading => {
                "color grading brightness contrast saturation gamma hue shift temperature grayscale invert b&w noir"
            }
            Self::VegasGlow => "vegas glow bloom highlight threshold radius",
            Self::BlurSharpen => "blur sharpen gaussian unsharp mask pixelate mosaic",
            Self::CreativeGlitch => {
                "creative glitch chromatic aberration rgb split mirror horizontal vertical vignette beat flash camera shake"
            }
            Self::PanCrop => {
                "pan crop zoom rotation angle opacity gain keyframe animation ease"
            }
            Self::Presets => "presets rgb beat drop cinematic zoom noir butter smooth slowmo",
        };
        self.label().to_ascii_lowercase().contains(&q) || haystack.contains(&q)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PreviewZoom {
    Fit,
    Pct50,
    Pct100,
    Pct200,
}

impl PreviewZoom {
    fn label(self) -> &'static str {
        match self {
            Self::Fit => "Fit",
            Self::Pct50 => "50%",
            Self::Pct100 => "100%",
            Self::Pct200 => "200%",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PropsTab {
    Video,
    Audio,
    Summary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrackAction {
    InsertVideo(usize),
    InsertAudio(usize),
    Duplicate(usize),
    MoveUp(usize),
    MoveDown(usize),
    Delete(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PreviewQuality {
    DraftQuarter,
    PreviewHalf,
    BestFull,
}

impl PreviewQuality {
    fn label(self) -> &'static str {
        match self {
            Self::DraftQuarter => "Draft (Quarter)",
            Self::PreviewHalf => "Preview (Half)",
            Self::BestFull => "Best (Full)",
        }
    }

    fn dims(self) -> (u32, u32) {
        match self {
            Self::DraftQuarter => (480, 270),
            Self::PreviewHalf => (854, 480),
            Self::BestFull => (1280, 720),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClipDragMode {
    Move,
    TrimLeft,
    TrimRight,
    TimeStretchRight,
    FadeIn,
    FadeOut,
    Envelope,
}

#[derive(Debug, Clone)]
struct ClipDragState {
    clip_id: u64,
    group_id: Option<u64>,
    orig_track_idx: usize,
    track_kind: TrackKind,
    mode: ClipDragMode,
    start_mouse_x: f32,
    start_mouse_y: f32,
    orig_start: f64,
    orig_dur: f64,
    orig_src_in: f64,
    orig_speed: f64,
    orig_opacity: f32,
    orig_gain_db: f32,
    clip_rect_top: f32,
    clip_rect_bottom: f32,
    grouped_orig_starts: Vec<(u64, f64)>,
}

pub struct RegasApp {
    project: RegasProject,
    project_path: Option<PathBuf>,

    // Undo / Redo
    undo_stack: Vec<RegasProject>,
    redo_stack: Vec<RegasProject>,
    committed_project: RegasProject,

    // Clipboard for Ctrl+C / Ctrl+X / Ctrl+V
    clipboard_clip: Option<(TrackKind, ClipEvent)>,

    // Engines & Async Import
    bins: FfmpegBins,
    frame_cache: AsyncFrameCache,
    audio: AudioEngine,
    bg_progress: SharedBgProgress,
    probe_tx: mpsc::Sender<AsyncProbeResult>,
    probe_rx: mpsc::Receiver<AsyncProbeResult>,
    filmstrips_raw: Arc<Mutex<HashMap<u64, Vec<RgbaImage>>>>,
    filmstrip_tex: HashMap<u64, Vec<egui::TextureHandle>>,

    // Playback & Preview
    playhead_sec: f64,
    is_playing: bool,
    shuttle_rate: f64,
    last_frame_instant: Instant,
    last_preview_refresh: Instant,
    preview_quality: PreviewQuality,
    preview_zoom: PreviewZoom,
    preview_tex: Option<egui::TextureHandle>,
    gpu_preview: Option<Arc<Mutex<GpuPreviewState>>>,
    bypass_fx: bool,
    split_compare: bool,
    show_safe_grid: bool,
    preview_blend_enabled: bool,
    master_muted: bool,
    master_prev_vol: f32,

    // UI State
    left_tab: LeftDockTab,
    media_bin: MediaBinFilter,
    fx_plugin: VideoFxPlugin,
    fx_search: String,
    fx_category: FxCategory,
    fx_favorites: HashSet<VideoFxPlugin>,
    trans_search: String,
    selected_clip_id: Option<u64>,
    selected_clips: Vec<u64>,
    context_clip_id: Option<u64>,
    selected_asset_id: Option<u64>,
    dragging_asset_id: Option<u64>,
    px_per_sec: f32,
    scroll_x_sec: f64,
    last_lane_width: f32,
    drag_clip: Option<ClipDragState>,
    dragging_playhead: bool,
    dragging_loop_anchor: Option<f64>,
    record_armed_tracks: HashSet<u64>,
    new_text_buf: String,

    // Modals
    show_render_modal: bool,
    show_props_modal: bool,
    props_tab: PropsTab,
    show_shortcuts_modal: bool,
    render_job: Option<RenderJob>,

    status_msg: String,
    status_is_error: bool,
}

impl RegasApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        configure_vegas_dark_theme(&cc.egui_ctx);
        let bins = FfmpegBins::discover();
        let frame_cache = AsyncFrameCache::new(bins.ffmpeg.clone());
        let project = RegasProject::default();
        let committed_project = project.clone();
        let bg_progress = Arc::new(Mutex::new(BackgroundProgress::default()));
        let (probe_tx, probe_rx) = mpsc::channel();

        let gpu_preview = cc
            .gl
            .as_ref()
            .and_then(|gl| GpuPreviewState::new(gl).ok())
            .map(|st| Arc::new(Mutex::new(st)));

        let status_msg = if bins.is_ready() {
            if gpu_preview.is_some() {
                "Ready — GPU GLSL + CUDA/NVENC Active".to_string()
            } else {
                "Ready — CPU Preview + NVENC Active".to_string()
            }
        } else {
            "Warning: ffmpeg.exe / ffprobe.exe not found — set path in Options -> Locate ffmpeg.exe"
                .to_string()
        };
        let status_is_error = !bins.is_ready();

        Self {
            project,
            project_path: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            committed_project,
            clipboard_clip: None,
            bins,
            frame_cache,
            audio: AudioEngine::new(),
            bg_progress,
            probe_tx,
            probe_rx,
            filmstrips_raw: Arc::new(Mutex::new(HashMap::new())),
            filmstrip_tex: HashMap::new(),
            playhead_sec: 0.0,
            is_playing: false,
            shuttle_rate: 1.0,
            last_frame_instant: Instant::now(),
            last_preview_refresh: Instant::now(),
            preview_quality: PreviewQuality::PreviewHalf,
            preview_zoom: PreviewZoom::Fit,
            preview_tex: None,
            gpu_preview,
            bypass_fx: false,
            split_compare: false,
            show_safe_grid: false,
            preview_blend_enabled: false,
            master_muted: false,
            master_prev_vol: 1.0,
            left_tab: LeftDockTab::ProjectMedia,
            media_bin: MediaBinFilter::All,
            fx_plugin: VideoFxPlugin::FrameBlending,
            fx_search: String::new(),
            fx_category: FxCategory::All,
            fx_favorites: HashSet::from([VideoFxPlugin::FrameBlending, VideoFxPlugin::ColorGrading]),
            trans_search: String::new(),
            selected_clip_id: None,
            selected_clips: Vec::new(),
            context_clip_id: None,
            selected_asset_id: None,
            dragging_asset_id: None,
            px_per_sec: 55.0,
            scroll_x_sec: 0.0,
            last_lane_width: 900.0,
            drag_clip: None,
            dragging_playhead: false,
            dragging_loop_anchor: None,
            record_armed_tracks: HashSet::new(),
            new_text_buf: "Title Overlay".to_string(),
            show_render_modal: false,
            show_props_modal: false,
            props_tab: PropsTab::Video,
            show_shortcuts_modal: false,
            render_job: None,
            status_msg,
            status_is_error,
        }
    }

    fn is_clip_selected(&self, clip_id: u64) -> bool {
        self.selected_clip_id == Some(clip_id) || self.selected_clips.contains(&clip_id)
    }

    fn select_single_clip(&mut self, clip_id: u64) {
        self.selected_clip_id = Some(clip_id);
        self.selected_clips.clear();
        self.selected_clips.push(clip_id);
    }

    fn clear_clip_selection(&mut self) {
        self.selected_clip_id = None;
        self.selected_clips.clear();
    }

    fn select_all_clips(&mut self) {
        self.selected_clips.clear();
        for tr in &self.project.tracks {
            for c in &tr.clips {
                self.selected_clips.push(c.id);
            }
        }
        self.selected_clip_id = self.selected_clips.first().copied();
        let n = self.selected_clips.len();
        self.set_status(format!("Selected {n} event(s) (Ctrl+A)"), false);
    }

    fn group_selected_clips(&mut self) {
        let mut ids: Vec<u64> = self.selected_clips.clone();
        if let Some(sid) = self.selected_clip_id {
            if !ids.contains(&sid) {
                ids.push(sid);
            }
        }
        if ids.len() < 2 {
            self.set_status("Select 2 or more clips (Ctrl+Click) to group (G)", false);
            return;
        }
        let gid = self.project.alloc_id();
        let mut grouped = 0usize;
        for tr in &mut self.project.tracks {
            for c in &mut tr.clips {
                if ids.contains(&c.id) {
                    c.group_id = Some(gid);
                    grouped += 1;
                }
            }
        }
        if grouped >= 2 {
            self.push_undo();
            self.set_status(format!("Grouped {grouped} events (G)"), false);
        }
    }

    fn snap_time(
        &self,
        raw_start: f64,
        dur: f64,
        ignore_clip_id: Option<u64>,
        ignore_group_id: Option<u64>,
    ) -> f64 {
        let new_start = raw_start.max(0.0);
        if !self.project.snapping {
            return new_start;
        }
        let snap_thresh = (10.0 / self.px_per_sec.max(1.0)) as f64;
        let mut snap_pts = vec![0.0, self.playhead_sec];
        for m in &self.project.markers {
            snap_pts.push(m.time_sec);
        }
        for tr in &self.project.tracks {
            for oc in &tr.clips {
                let skip_self = ignore_clip_id == Some(oc.id);
                let skip_grp = ignore_group_id.is_some() && oc.group_id == ignore_group_id;
                if !skip_self && !skip_grp {
                    snap_pts.push(oc.start_sec);
                    snap_pts.push(oc.end_sec());
                }
            }
        }
        for pt in snap_pts {
            if (new_start - pt).abs() < snap_thresh {
                return pt.max(0.0);
            }
            if ((new_start + dur) - pt).abs() < snap_thresh {
                return (pt - dur).max(0.0);
            }
        }
        new_start
    }

    fn set_status(&mut self, msg: impl Into<String>, is_error: bool) {
        self.status_msg = msg.into();
        self.status_is_error = is_error;
    }

    fn push_undo(&mut self) {
        if self.project != self.committed_project {
            self.undo_stack.push(self.committed_project.clone());
            if self.undo_stack.len() > 80 {
                self.undo_stack.remove(0);
            }
            self.redo_stack.clear();
            self.committed_project = self.project.clone();
        }
    }

    fn undo(&mut self) {
        if self.project != self.committed_project {
            self.redo_stack.push(self.project.clone());
            self.project = self.committed_project.clone();
            self.set_status("Undo (Ctrl+Z)", false);
            return;
        }
        if let Some(prev) = self.undo_stack.pop() {
            self.redo_stack.push(self.project.clone());
            self.project = prev.clone();
            self.committed_project = prev;
            self.set_status("Undo (Ctrl+Z)", false);
        }
    }

    fn redo(&mut self) {
        if let Some(next) = self.redo_stack.pop() {
            self.undo_stack.push(self.committed_project.clone());
            self.project = next.clone();
            self.committed_project = next;
            self.set_status("Redo (Ctrl+Y)", false);
        }
    }

    fn new_project(&mut self) {
        self.stop_playback();
        self.project = RegasProject::default();
        self.committed_project = self.project.clone();
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.project_path = None;
        self.playhead_sec = 0.0;
        self.clear_clip_selection();
        self.selected_asset_id = None;
        self.record_armed_tracks.clear();
        self.master_muted = false;
        self.set_status("Created new project", false);
    }

    /// 100% Non-blocking async media import: spawns background ffprobe threads so UI never stutters.
    fn import_media_paths(&mut self, paths: &[PathBuf], auto_place_on_timeline: bool) {
        let mut queued = 0usize;
        for path in paths {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            if ext == "regas" {
                self.load_project_file(path);
                continue;
            }
            let id = self.project.alloc_id();
            spawn_probe_media(
                self.bins.clone(),
                path.clone(),
                id,
                auto_place_on_timeline,
                Arc::clone(&self.bg_progress),
                self.probe_tx.clone(),
            );
            queued += 1;
        }
        if queued > 0 {
            self.set_status(
                if queued == 1 {
                    "Importing media..."
                } else {
                    "Importing media files..."
                },
                false,
            );
        }
    }

    /// Launches background PCM peak decode, 60fps GPU proxy build, and fast keyframe filmstrip extraction.
    fn spawn_asset_background_jobs(&self, asset: &MediaAsset) {
        let id = asset.id;
        if asset.has_audio {
            if let Some(ff) = self.bins.ffmpeg.clone() {
                let cache = Arc::clone(&self.audio.cache);
                let bg = Arc::clone(&self.bg_progress);
                let p = asset.path.clone();
                let name = asset.name.clone();
                let dur = asset.duration_sec;
                std::thread::spawn(move || {
                    if let Ok(dec) = decode_audio_pcm(&ff, &p, &name, dur, Some(&bg)) {
                        cache.lock().unwrap().insert(id, dec);
                    }
                });
            }
        }

        if asset.has_video && asset.fps > 65.0 {
            self.frame_cache
                .request_proxy_if_high_fps(asset, Some(Arc::clone(&self.bg_progress)));
        }

        if asset.has_video && asset.kind == MediaKind::Video {
            if let Some(ff) = self.bins.ffmpeg.clone() {
                let strips = Arc::clone(&self.filmstrips_raw);
                let p = asset.path.clone();
                let dur = asset.duration_sec;
                std::thread::spawn(move || {
                    let imgs = extract_filmstrip(&ff, &p, dur, 8);
                    if !imgs.is_empty() {
                        strips.lock().unwrap().insert(id, imgs);
                    }
                });
            }
        } else if asset.kind == MediaKind::Image {
            let strips = Arc::clone(&self.filmstrips_raw);
            let p = asset.path.clone();
            std::thread::spawn(move || {
                if let Ok(img) = image::open(&p) {
                    let thumb = img.resize_to_fill(
                        160,
                        90,
                        image::imageops::FilterType::Triangle,
                    );
                    strips.lock().unwrap().insert(id, vec![thumb.to_rgba8()]);
                }
            });
        }
    }

    /// Drains completed async probes each frame without blocking UI rendering.
    fn poll_async_probes(&mut self) {
        while let Ok(res) = self.probe_rx.try_recv() {
            match res.asset {
                Ok(asset) => {
                    let id = asset.id;
                    let msg = format!(
                        "Imported {} ({}x{}, {:.0} fps, {:.1}s)",
                        asset.name, asset.width, asset.height, asset.fps, asset.duration_sec
                    );
                    self.spawn_asset_background_jobs(&asset);
                    self.project.assets.push(asset);
                    self.selected_asset_id = Some(id);
                    if res.auto_place {
                        self.add_asset_to_timeline(id, self.playhead_sec);
                    }
                    self.push_undo();
                    self.set_status(msg, false);
                }
                Err(e) => self.set_status(e, true),
            }
        }
    }

    fn open_import_dialog(&mut self, auto_place: bool) {
        if let Some(files) = rfd::FileDialog::new()
            .add_filter(
                "Media Files",
                &[
                    "mp4", "mkv", "mov", "avi", "webm", "mp3", "wav", "flac", "ogg", "m4a", "png",
                    "jpg", "jpeg", "webp",
                ],
            )
            .pick_files()
        {
            self.import_media_paths(&files, auto_place);
        }
    }

    fn add_asset_to_timeline(&mut self, asset_id: u64, at_sec: f64) {
        let Some(asset) = self.project.find_asset(asset_id).cloned() else {
            return;
        };
        let group_id = if asset.has_video && asset.has_audio {
            Some(self.project.alloc_id())
        } else {
            None
        };

        let mut new_sel = None;
        let clip_dur = asset.duration_sec.max(0.5);
        let mut place_at = at_sec;

        if asset.has_video {
            let v_idx = self
                .project
                .tracks
                .iter()
                .rposition(|t| t.kind == TrackKind::Video)
                .unwrap_or_else(|| {
                    let tid = self.project.alloc_id();
                    self.project.tracks.insert(0, Track::new_video(tid, "Video"));
                    0
                });
            // If playhead is at 0.0 and a video clip already starts there, append neatly after the last clip
            if place_at < 0.01
                && self.project.tracks[v_idx]
                    .clips
                    .iter()
                    .any(|c| c.start_sec < 0.05 && c.end_sec() > 0.05)
            {
                place_at = self.project.tracks[v_idx]
                    .clips
                    .iter()
                    .map(|c| c.end_sec())
                    .fold(0.0_f64, f64::max);
            }
            let cid = self.project.alloc_id();
            let mut clip = ClipEvent::new_video(cid, &asset, place_at, group_id);
            clip.resample = self.project.default_resample;
            clip.blend_curve = self.project.default_blend_curve;
            self.project.tracks[v_idx].clips.push(clip);
            new_sel = Some(cid);
        }

        if asset.has_audio {
            let overlaps = |tr: &Track, start: f64, dur: f64| -> bool {
                let end = start + dur;
                tr.clips
                    .iter()
                    .any(|c| c.start_sec < end - 0.01 && c.end_sec() > start + 0.01)
            };

            let a_idx = if asset.has_video {
                // Linked gameplay audio: first audio track without overlap at place_at, else first audio track
                self.project
                    .tracks
                    .iter()
                    .position(|t| t.kind == TrackKind::Audio && !overlaps(t, place_at, clip_dur))
                    .or_else(|| {
                        self.project
                            .tracks
                            .iter()
                            .position(|t| t.kind == TrackKind::Audio)
                    })
            } else {
                // Audio-only music/SFX: NEVER overwrite gameplay audio — pick a free Audio track or create a new Music track!
                self.project
                    .tracks
                    .iter()
                    .rposition(|t| t.kind == TrackKind::Audio && !overlaps(t, place_at, clip_dur))
            };
            let a_idx = a_idx.unwrap_or_else(|| {
                let tid = self.project.alloc_id();
                let name = if asset.has_video {
                    "Audio".to_string()
                } else {
                    let count = self
                        .project
                        .tracks
                        .iter()
                        .filter(|t| t.kind == TrackKind::Audio)
                        .count();
                    if count <= 1 {
                        "Music".to_string()
                    } else {
                        format!("Audio {}", count + 1)
                    }
                };
                self.project.tracks.push(Track::new_audio(tid, name));
                self.project.tracks.len() - 1
            });
            let cid = self.project.alloc_id();
            let clip = ClipEvent::new_audio(cid, &asset, place_at, group_id);
            self.project.tracks[a_idx].clips.push(clip);
            if new_sel.is_none() {
                new_sel = Some(cid);
            }
        }

        if let Some(sid) = new_sel {
            self.select_single_clip(sid);
        }
        self.push_undo();
        self.set_status(
            format!("Added {} to timeline at {:.2}s", asset.name, place_at),
            false,
        );
    }

    fn add_asset_to_track_at(&mut self, asset_id: u64, target_track_idx: usize, at_sec: f64) {
        let Some(asset) = self.project.find_asset(asset_id).cloned() else {
            return;
        };
        let Some(target_kind) = self.project.tracks.get(target_track_idx).map(|t| t.kind) else {
            self.add_asset_to_timeline(asset_id, at_sec);
            return;
        };

        let place_at = at_sec.max(0.0);
        let clip_dur = asset.duration_sec.max(0.5);

        // If dropped on a track whose kind matches the asset, place directly onto that track
        if target_kind == TrackKind::Video && asset.has_video {
            let group_id = if asset.has_audio {
                Some(self.project.alloc_id())
            } else {
                None
            };
            let cid = self.project.alloc_id();
            let mut clip = ClipEvent::new_video(cid, &asset, place_at, group_id);
            clip.resample = self.project.default_resample;
            clip.blend_curve = self.project.default_blend_curve;
            self.project.tracks[target_track_idx].clips.push(clip);

            if asset.has_audio {
                let overlaps = |tr: &Track, start: f64, dur: f64| -> bool {
                    let end = start + dur;
                    tr.clips
                        .iter()
                        .any(|c| c.start_sec < end - 0.01 && c.end_sec() > start + 0.01)
                };
                let a_idx = self
                    .project
                    .tracks
                    .iter()
                    .position(|t| t.kind == TrackKind::Audio && !overlaps(t, place_at, clip_dur))
                    .or_else(|| {
                        self.project
                            .tracks
                            .iter()
                            .position(|t| t.kind == TrackKind::Audio)
                    })
                    .unwrap_or_else(|| {
                        let tid = self.project.alloc_id();
                        self.project.tracks.push(Track::new_audio(tid, "Audio"));
                        self.project.tracks.len() - 1
                    });
                let aid_clip = self.project.alloc_id();
                let aclip = ClipEvent::new_audio(aid_clip, &asset, place_at, group_id);
                self.project.tracks[a_idx].clips.push(aclip);
            }
            self.select_single_clip(cid);
            self.push_undo();
            self.set_status(
                format!(
                    "Dropped {} onto {} at {:.2}s",
                    asset.name, self.project.tracks[target_track_idx].name, place_at
                ),
                false,
            );
        } else if target_kind == TrackKind::Audio && asset.has_audio {
            let cid = self.project.alloc_id();
            let clip = ClipEvent::new_audio(cid, &asset, place_at, None);
            self.project.tracks[target_track_idx].clips.push(clip);
            self.select_single_clip(cid);
            self.push_undo();
            self.set_status(
                format!(
                    "Dropped {} onto {} at {:.2}s",
                    asset.name, self.project.tracks[target_track_idx].name, place_at
                ),
                false,
            );
        } else {
            self.add_asset_to_timeline(asset_id, place_at);
        }
    }

    fn remove_asset_by_id(&mut self, asset_id: u64) {
        self.project.assets.retain(|a| a.id != asset_id);
        for tr in &mut self.project.tracks {
            tr.clips.retain(|c| c.asset_id != Some(asset_id));
        }
        self.filmstrip_tex.remove(&asset_id);
        if self.selected_asset_id == Some(asset_id) {
            self.selected_asset_id = self.project.assets.first().map(|a| a.id);
        }
        self.push_undo();
        self.set_status("Removed media from Project Media", false);
    }

    /// VEGAS Pro iconic `S` Split Event at Playhead!
    fn split_at_playhead(&mut self) {
        let t = self.playhead_sec;
        let target_group = self
            .selected_clip_id
            .and_then(|id| self.project.find_clip(id))
            .and_then(|(_, c)| c.group_id);

        let mut split_count = 0usize;
        let mut locked_hit = false;
        let new_group_right = target_group.map(|_| self.project.alloc_id());

        for tr_idx in 0..self.project.tracks.len() {
            let mut to_add = Vec::new();
            for clip_idx in 0..self.project.tracks[tr_idx].clips.len() {
                let c = self.project.tracks[tr_idx].clips[clip_idx].clone();
                let matches_sel = match self.selected_clip_id {
                    Some(sel) => {
                        c.id == sel
                            || self.selected_clips.contains(&c.id)
                            || (target_group.is_some() && c.group_id == target_group)
                    }
                    None => true,
                };
                if !matches_sel {
                    continue;
                }
                if t > c.start_sec + 0.04 && t < c.end_sec() - 0.04 {
                    if c.locked {
                        locked_hit = true;
                        continue;
                    }
                    let left_dur = t - c.start_sec;
                    let right_dur = c.duration_sec - left_dur;
                    let new_id = self.project.alloc_id();
                    let mut right = c.clone();
                    right.id = new_id;
                    right.start_sec = t;
                    right.duration_sec = right_dur;
                    right.source_in_sec = c.source_in_sec + left_dur * c.speed;
                    right.fade_in_sec = 0.0;
                    if target_group.is_some() {
                        right.group_id = new_group_right;
                    }

                    let left = &mut self.project.tracks[tr_idx].clips[clip_idx];
                    left.duration_sec = left_dur;
                    left.fade_out_sec = 0.0;
                    to_add.push(right);
                    split_count += 1;
                }
            }
            for r in to_add {
                self.select_single_clip(r.id);
                self.project.tracks[tr_idx].clips.push(r);
            }
        }

        if split_count > 0 {
            self.push_undo();
            self.set_status(format!("Split {split_count} event(s) at {:.2}s (S)", t), false);
        } else if locked_hit {
            self.set_status("Event is locked", false);
        } else {
            self.set_status("Place playhead inside an event to split (S)", false);
        }
    }

    fn split_all_tracks_at_cursor(&mut self) {
        let t = self.playhead_sec;
        let mut split_count = 0usize;
        let mut locked_hit = false;

        for tr_idx in 0..self.project.tracks.len() {
            let mut to_add = Vec::new();
            for clip_idx in 0..self.project.tracks[tr_idx].clips.len() {
                let c = self.project.tracks[tr_idx].clips[clip_idx].clone();
                if t > c.start_sec + 0.04 && t < c.end_sec() - 0.04 {
                    if c.locked {
                        locked_hit = true;
                        continue;
                    }
                    let left_dur = t - c.start_sec;
                    let right_dur = c.duration_sec - left_dur;
                    let new_id = self.project.alloc_id();
                    let mut right = c.clone();
                    right.id = new_id;
                    right.start_sec = t;
                    right.duration_sec = right_dur;
                    right.source_in_sec = c.source_in_sec + left_dur * c.speed;
                    right.fade_in_sec = 0.0;
                    right.group_id = None;

                    let left = &mut self.project.tracks[tr_idx].clips[clip_idx];
                    left.duration_sec = left_dur;
                    left.fade_out_sec = 0.0;
                    to_add.push(right);
                    split_count += 1;
                }
            }
            for r in to_add {
                self.project.tracks[tr_idx].clips.push(r);
            }
        }

        if split_count > 0 {
            self.push_undo();
            self.set_status(
                format!("Split {split_count} event(s) across all tracks at {:.2}s", t),
                false,
            );
        } else if locked_hit {
            self.set_status("Event is locked", false);
        } else {
            self.set_status("No unlocked events under cursor to split", false);
        }
    }

    fn delete_selected_clip(&mut self, ripple: bool) {
        let mut target_ids: Vec<u64> = self.selected_clips.clone();
        if let Some(sel_id) = self.selected_clip_id {
            if !target_ids.contains(&sel_id) {
                target_ids.push(sel_id);
            }
        }
        if target_ids.is_empty() {
            return;
        }

        let mut target_groups: HashSet<u64> = HashSet::new();
        let mut del_ranges: Vec<(f64, f64)> = Vec::new();
        let mut locked_found = false;
        let mut deletable_ids: HashSet<u64> = HashSet::new();

        for &id in &target_ids {
            if let Some((_, c)) = self.project.find_clip(id) {
                if c.locked {
                    locked_found = true;
                    continue;
                }
                deletable_ids.insert(c.id);
                del_ranges.push((c.start_sec, c.duration_sec));
                if let Some(gid) = c.group_id {
                    target_groups.insert(gid);
                }
            }
        }

        if deletable_ids.is_empty() {
            if locked_found {
                self.set_status("Event is locked", false);
            }
            return;
        }

        let (del_start, del_dur) = del_ranges
            .iter()
            .copied()
            .min_by(|a, b| a.0.partial_cmp(&b.0).unwrap())
            .unwrap_or((0.0, 0.0));

        for tr in &mut self.project.tracks {
            tr.clips.retain(|c| {
                if c.locked {
                    return true;
                }
                let in_ids = deletable_ids.contains(&c.id);
                let in_grp = c.group_id.is_some_and(|g| target_groups.contains(&g));
                !(in_ids || in_grp)
            });
            if ripple {
                for c in &mut tr.clips {
                    if !c.locked && c.start_sec >= del_start + del_dur - 0.01 {
                        c.start_sec = (c.start_sec - del_dur).max(0.0);
                    }
                }
            }
        }
        self.clear_clip_selection();
        self.push_undo();
        self.set_status(
            if ripple {
                "Ripple deleted event(s) (Ctrl+Del)"
            } else {
                "Deleted event(s) (Del)"
            },
            false,
        );
    }

    fn copy_selected_clip(&mut self) {
        if let Some(sel_id) = self.selected_clip_id {
            if let Some((ti, c)) = self.project.find_clip(sel_id) {
                let kind = self.project.tracks[ti].kind;
                self.clipboard_clip = Some((kind, c.clone()));
                self.set_status(format!("Copied event: {}", c.name), false);
            }
        }
    }

    fn cut_selected_clip(&mut self) {
        self.copy_selected_clip();
        if self.selected_clip_id.is_some() {
            self.delete_selected_clip(self.project.auto_ripple);
            self.set_status("Cut event (Ctrl+X)", false);
        }
    }

    fn paste_clip_at_playhead(&mut self) {
        let Some((kind, mut clip)) = self.clipboard_clip.clone() else {
            return;
        };
        let new_id = self.project.alloc_id();
        clip.id = new_id;
        clip.start_sec = self.playhead_sec;
        clip.group_id = None;
        let target_idx = self
            .project
            .tracks
            .iter()
            .position(|t| t.kind == kind)
            .unwrap_or_else(|| {
                let tid = self.project.alloc_id();
                match kind {
                    TrackKind::Video => {
                        self.project.tracks.insert(0, Track::new_video(tid, "Video"));
                        0
                    }
                    TrackKind::Audio => {
                        self.project.tracks.push(Track::new_audio(tid, "Audio"));
                        self.project.tracks.len() - 1
                    }
                }
            });
        self.project.tracks[target_idx].clips.push(clip);
        self.select_single_clip(new_id);
        self.push_undo();
        self.set_status(
            format!("Pasted event at {:.2}s (Ctrl+V)", self.playhead_sec),
            false,
        );
    }

    fn duplicate_selected_clip(&mut self) {
        let Some(sel_id) = self.selected_clip_id else {
            return;
        };
        let Some((ti, orig)) = self.project.find_clip(sel_id) else {
            return;
        };
        let mut dup = orig.clone();
        let end_sec = dup.end_sec();
        let new_id = self.project.alloc_id();
        dup.id = new_id;
        dup.start_sec = end_sec;
        dup.group_id = None;
        dup.locked = false;
        self.project.tracks[ti].clips.push(dup);
        self.select_single_clip(new_id);
        self.push_undo();
        self.set_status("Duplicated event (Ctrl+D)", false);
    }

    fn ungroup_selected(&mut self) {
        if let Some(sel_id) = self.selected_clip_id {
            if let Some((_, c)) = self.project.find_clip(sel_id) {
                if let Some(gid) = c.group_id {
                    for tr in &mut self.project.tracks {
                        for cl in &mut tr.clips {
                            if cl.group_id == Some(gid) {
                                cl.group_id = None;
                            }
                        }
                    }
                    self.push_undo();
                    self.set_status("Ungrouped audio/video events (U)", false);
                }
            }
        }
    }

    fn insert_marker_at_playhead(&mut self) {
        let mid = self.project.alloc_id();
        let num = self.project.markers.len() + 1;
        self.project.markers.push(Marker {
            id: mid,
            time_sec: self.playhead_sec,
            label: format!("{num}"),
        });
        self.push_undo();
        self.set_status(
            format!("Inserted Marker {num} at {:.2}s (M)", self.playhead_sec),
            false,
        );
    }

    fn insert_video_track(&mut self) {
        let tid = self.project.alloc_id();
        let n = self
            .project
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Video)
            .count()
            + 1;
        self.project
            .tracks
            .insert(0, Track::new_video(tid, format!("Video {n}")));
        self.push_undo();
        self.set_status("Inserted Video Track (Ctrl+Shift+Q)", false);
    }

    fn insert_audio_track(&mut self) {
        let tid = self.project.alloc_id();
        let n = self
            .project
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Audio)
            .count()
            + 1;
        self.project
            .tracks
            .push(Track::new_audio(tid, format!("Audio {n}")));
        self.push_undo();
        self.set_status("Inserted Audio Track (Ctrl+Q)", false);
    }

    fn select_loop_around_selected_clip(&mut self) {
        if let Some(sel_id) = self.selected_clip_id {
            if let Some((_, c)) = self.project.find_clip(sel_id) {
                let s = c.start_sec;
                let e = c.end_sec();
                self.project.loop_in_sec = s;
                self.project.loop_out_sec = e;
                self.project.loop_enabled = true;
                self.push_undo();
                self.set_status(
                    format!("Loop region set around clip ({:.2}s .. {:.2}s)", s, e),
                    false,
                );
                return;
            }
        }
        self.set_status("Select a clip first to set loop region around it", false);
    }

    fn clear_loop_region(&mut self) {
        self.project.loop_in_sec = 0.0;
        self.project.loop_out_sec = 0.0;
        self.project.loop_enabled = false;
        self.push_undo();
        self.set_status("Cleared loop region", false);
    }

    fn clean_unused_media(&mut self) {
        let mut used: HashSet<u64> = HashSet::new();
        for tr in &self.project.tracks {
            for c in &tr.clips {
                if let Some(aid) = c.asset_id {
                    used.insert(aid);
                }
            }
        }
        let before = self.project.assets.len();
        let mut removed_ids = Vec::new();
        self.project.assets.retain(|a| {
            let keep = used.contains(&a.id);
            if !keep {
                removed_ids.push(a.id);
            }
            keep
        });
        for id in &removed_ids {
            self.filmstrip_tex.remove(id);
            if self.selected_asset_id == Some(*id) {
                self.selected_asset_id = None;
            }
        }
        if self.selected_asset_id.is_none() {
            self.selected_asset_id = self.project.assets.first().map(|a| a.id);
        }
        let removed = before.saturating_sub(self.project.assets.len());
        if removed > 0 {
            self.push_undo();
            self.set_status(format!("Cleaned {removed} unused media item(s)"), false);
        } else {
            self.set_status("No unused media in project", false);
        }
    }

    fn clear_gpu_proxy_cache(&mut self) {
        let dir = std::env::temp_dir().join("regas_proxies");
        if dir.exists() {
            match std::fs::remove_dir_all(&dir) {
                Ok(()) => self.set_status("Cleared GPU proxy cache (regas_proxies)", false),
                Err(e) => self.set_status(format!("Could not clear proxy cache: {e}"), true),
            }
        } else {
            self.set_status("GPU proxy cache is already empty", false);
        }
    }

    fn toggle_master_mute(&mut self) {
        if self.master_muted {
            self.master_muted = false;
            self.project.master_volume = self.master_prev_vol.clamp(0.1, 2.0);
            if self.is_playing && (self.shuttle_rate - 1.0).abs() < 0.05 {
                self.audio.play_from(&self.project, self.playhead_sec);
            }
            self.set_status("Master Bus: Unmuted", false);
        } else {
            self.master_muted = true;
            if self.project.master_volume > 0.02 {
                self.master_prev_vol = self.project.master_volume;
            }
            self.project.master_volume = 0.0;
            self.audio.stop();
            self.set_status("Master Bus: Muted", false);
        }
    }

    fn scale_track_heights(&mut self, delta: f32) {
        for tr in &mut self.project.tracks {
            tr.height = (tr.height + delta).clamp(52.0, 140.0);
        }
    }

    fn apply_track_action(&mut self, action: TrackAction) {
        match action {
            TrackAction::InsertVideo(idx) => {
                let tid = self.project.alloc_id();
                let n = self
                    .project
                    .tracks
                    .iter()
                    .filter(|t| t.kind == TrackKind::Video)
                    .count()
                    + 1;
                let pos = idx.min(self.project.tracks.len());
                self.project
                    .tracks
                    .insert(pos, Track::new_video(tid, format!("Video {n}")));
                self.push_undo();
                self.set_status("Inserted Video Track", false);
            }
            TrackAction::InsertAudio(idx) => {
                let tid = self.project.alloc_id();
                let n = self
                    .project
                    .tracks
                    .iter()
                    .filter(|t| t.kind == TrackKind::Audio)
                    .count()
                    + 1;
                let pos = (idx + 1).min(self.project.tracks.len());
                self.project
                    .tracks
                    .insert(pos, Track::new_audio(tid, format!("Audio {n}")));
                self.push_undo();
                self.set_status("Inserted Audio Track", false);
            }
            TrackAction::Duplicate(idx) => {
                if let Some(orig) = self.project.tracks.get(idx).cloned() {
                    let mut dup = orig;
                    dup.id = self.project.alloc_id();
                    dup.name = format!("{} (Copy)", dup.name);
                    for c in &mut dup.clips {
                        c.id = self.project.alloc_id();
                        c.group_id = None;
                    }
                    self.project.tracks.insert(idx + 1, dup);
                    self.push_undo();
                    self.set_status("Duplicated track", false);
                }
            }
            TrackAction::MoveUp(idx) => {
                if idx > 0 && idx < self.project.tracks.len() {
                    self.project.tracks.swap(idx, idx - 1);
                    self.push_undo();
                    self.set_status("Moved track up", false);
                }
            }
            TrackAction::MoveDown(idx) => {
                if idx + 1 < self.project.tracks.len() {
                    self.project.tracks.swap(idx, idx + 1);
                    self.push_undo();
                    self.set_status("Moved track down", false);
                }
            }
            TrackAction::Delete(idx) => {
                if self.project.tracks.len() > 2 && idx < self.project.tracks.len() {
                    let tid = self.project.tracks[idx].id;
                    self.record_armed_tracks.remove(&tid);
                    self.project.tracks.remove(idx);
                    self.push_undo();
                    self.set_status("Deleted track", false);
                } else {
                    self.set_status("Cannot delete: project requires at least 2 tracks", false);
                }
            }
        }
    }

    fn toggle_play(&mut self) {
        self.is_playing = !self.is_playing;
        if self.shuttle_rate.abs() < 0.05 {
            self.shuttle_rate = 1.0;
        }
        self.last_frame_instant = Instant::now();
        if self.is_playing {
            if self.playhead_sec >= self.project.timeline_duration() - 0.05 {
                self.playhead_sec = if self.project.loop_enabled {
                    self.project.loop_in_sec
                } else {
                    0.0
                };
            }
            if (self.shuttle_rate - 1.0).abs() < 0.05 {
                self.audio.play_from(&self.project, self.playhead_sec);
            } else {
                self.audio.stop();
            }
        } else {
            self.audio.stop();
        }
    }

    fn stop_playback(&mut self) {
        self.is_playing = false;
        self.shuttle_rate = 1.0;
        self.audio.stop();
        self.frame_cache.stop_stream();
    }

    fn seek_to(&mut self, t: f64) {
        self.playhead_sec = t.max(0.0);
        self.frame_cache.stop_stream();
        if self.is_playing && (self.shuttle_rate - 1.0).abs() < 0.05 {
            self.audio.play_from(&self.project, self.playhead_sec);
        }
    }

    fn save_project_file(&mut self, save_as: bool) {
        let target = if !save_as {
            self.project_path.clone()
        } else {
            None
        }
        .or_else(|| {
            rfd::FileDialog::new()
                .add_filter("Regas Project", &["regas"])
                .set_file_name(&self.project.name)
                .save_file()
        });

        if let Some(path) = target {
            if let Some(n) = path.file_name().and_then(|s| s.to_str()) {
                self.project.name = n.to_string();
            }
            match serde_json::to_string_pretty(&self.project)
                .map_err(|e| e.to_string())
                .and_then(|s| std::fs::write(&path, s).map_err(|e| e.to_string()))
            {
                Ok(()) => {
                    self.project_path = Some(path.clone());
                    self.set_status(format!("Saved project -> {}", path.display()), false);
                }
                Err(e) => self.set_status(format!("Save failed: {e}"), true),
            }
        }
    }

    fn load_project_file(&mut self, path: &Path) {
        match std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|s| serde_json::from_str::<RegasProject>(&s).map_err(|e| e.to_string()))
        {
            Ok(proj) => {
                self.stop_playback();
                self.project = proj;
                self.committed_project = self.project.clone();
                self.undo_stack.clear();
                self.redo_stack.clear();
                self.project_path = Some(path.to_path_buf());
                self.playhead_sec = 0.0;
                self.clear_clip_selection();
                self.selected_asset_id = self.project.assets.first().map(|a| a.id);
                self.master_muted = self.project.master_volume <= 0.001;

                let assets = self.project.assets.clone();
                for a in &assets {
                    self.spawn_asset_background_jobs(a);
                }
                self.set_status(format!("Opened project {}", path.display()), false);
            }
            Err(e) => self.set_status(format!("Open project failed: {e}"), true),
        }
    }

    fn update_gpu_preview_uniforms(&mut self) {
        let Some(ref gpu_arc) = self.gpu_preview else {
            return;
        };
        let (pw, ph) = self.preview_quality.dims();
        let t = self.playhead_sec;
        let aspect = self.project.width as f32 / self.project.height.max(1) as f32;
        let any_solo = self
            .project
            .tracks
            .iter()
            .any(|tr| tr.kind == TrackKind::Video && tr.solo);

        let mut frame_a: Option<Arc<RgbaImage>> = None;
        let mut frame_b: Option<Arc<RgbaImage>> = None;
        let mut frame_ov: Option<Arc<RgbaImage>> = None;
        let mut params = GpuShaderParams::default();
        params.aspect = aspect;
        params.bypass_fx = self.bypass_fx;
        params.split_compare = self.split_compare;

        let playing_1x = self.is_playing && (self.shuttle_rate - 1.0).abs() < 0.05;

        for tr in self.project.tracks.iter().rev() {
            if tr.kind != TrackKind::Video || tr.muted || (any_solo && !tr.solo) {
                continue;
            }
            let mut active: Vec<&ClipEvent> = tr
                .clips
                .iter()
                .filter(|c| !c.muted && t >= c.start_sec && t < c.end_sec())
                .collect();
            active.sort_by(|a, b| a.start_sec.partial_cmp(&b.start_sec).unwrap());
            if active.is_empty() {
                continue;
            }

            if active[0].text_gen.is_some() || active[0].solid_color.is_some() {
                let c = active[0];
                let local_t = t - c.start_sec;
                let op = c.opacity * tr.level * compute_fade_factor(c, local_t);
                if let Some(ref tg) = c.text_gen {
                    frame_ov = Some(Arc::new(render_text_generator(tg, pw, ph, op)));
                } else if let Some(col) = c.solid_color {
                    let a = (op * 255.0).clamp(0.0, 255.0) as u8;
                    frame_ov = Some(Arc::new(RgbaImage::from_pixel(
                        pw,
                        ph,
                        Rgba([col[0], col[1], col[2], a]),
                    )));
                }
                continue;
            }

            let fetch_raw = |clip: &ClipEvent| -> Option<Arc<RgbaImage>> {
                let aid = clip.asset_id?;
                let asset = self.project.find_asset(aid)?;
                let local_t = t - clip.start_sec;
                let src_t = if clip.reversed {
                    (clip.source_in_sec + (clip.duration_sec - local_t).max(0.0) * clip.speed)
                        .max(0.0)
                } else {
                    clip.source_in_sec + local_t * clip.speed
                };
                let blend_n = if self.preview_blend_enabled && !self.bypass_fx {
                    match clip.resample {
                        ResampleMode::DisableResample => 1,
                        ResampleMode::SmartResample => {
                            if asset.fps > 65.0 { 3 } else { 1 }
                        }
                        ResampleMode::ForceResample
                        | ResampleMode::WeightedBlend
                        | ResampleMode::InterpolateBlend
                        | ResampleMode::OpticalFlow => clip.blend_frames.clamp(2, 4),
                    }
                } else {
                    1
                };
                self.frame_cache
                    .get_or_request(asset, src_t, pw, ph, blend_n, playing_1x, clip.speed)
            };

            let c0 = active[0];
            let local_t0 = t - c0.start_sec;
            let fade0 = compute_fade_factor(c0, local_t0) * c0.opacity * tr.level;
            frame_a = fetch_raw(c0);
            params = GpuShaderParams::from_clip(
                c0,
                local_t0,
                fade0,
                aspect,
                self.bypass_fx,
                self.split_compare,
            );

            if active.len() >= 2 && self.project.auto_crossfade {
                let c1 = active[1];
                let overlap = (c0.end_sec() - c1.start_sec).max(0.01);
                let frac = ((t - c1.start_sec) / overlap).clamp(0.0, 1.0) as f32;
                frame_b = fetch_raw(c1);
                params.set_transition(c1.transition, frac);
            }
        }

        let mut st = gpu_arc.lock().unwrap();
        st.frame_a = frame_a;
        st.frame_b = frame_b;
        st.frame_ov = frame_ov;
        st.params = params;
    }

    fn save_preview_snapshot(&mut self) {
        let img = self.compose_preview_frame(1920, 1080);
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("PNG Image", &["png"])
            .set_file_name("snapshot.png")
            .save_file()
        {
            match img.save(&path) {
                Ok(()) => self.set_status(format!("Saved snapshot -> {}", path.display()), false),
                Err(e) => self.set_status(format!("Snapshot failed: {e}"), true),
            }
        }
    }

    fn compose_preview_frame(&self, pw: u32, ph: u32) -> RgbaImage {
        let mut canvas = RgbaImage::from_pixel(pw, ph, Rgba([0, 0, 0, 255]));
        let t = self.playhead_sec;
        let any_solo = self
            .project
            .tracks
            .iter()
            .any(|tr| tr.kind == TrackKind::Video && tr.solo);

        for tr in self.project.tracks.iter().rev() {
            if tr.kind != TrackKind::Video || tr.muted || (any_solo && !tr.solo) {
                continue;
            }
            let mut active: Vec<&ClipEvent> = tr
                .clips
                .iter()
                .filter(|c| !c.muted && t >= c.start_sec && t < c.end_sec())
                .collect();
            active.sort_by(|a, b| a.start_sec.partial_cmp(&b.start_sec).unwrap());

            if active.is_empty() {
                continue;
            }

            let render_single = |clip: &ClipEvent| -> Option<RgbaImage> {
                let local_t = t - clip.start_sec;
                if let Some(ref tg) = clip.text_gen {
                    let op = clip.opacity * tr.level * compute_fade_factor(clip, local_t);
                    return Some(render_text_generator(tg, pw, ph, op));
                }
                if let Some(col) = clip.solid_color {
                    let op = (clip.opacity * tr.level * compute_fade_factor(clip, local_t) * 255.0)
                        as u8;
                    return Some(RgbaImage::from_pixel(pw, ph, Rgba([col[0], col[1], col[2], op])));
                }
                let aid = clip.asset_id?;
                let asset = self.project.find_asset(aid)?;
                let src_t = if clip.reversed {
                    (clip.source_in_sec + (clip.duration_sec - local_t).max(0.0) * clip.speed)
                        .max(0.0)
                } else {
                    clip.source_in_sec + local_t * clip.speed
                };
                let blend_n = if self.preview_blend_enabled && !self.bypass_fx {
                    match clip.resample {
                        ResampleMode::DisableResample => 1,
                        ResampleMode::SmartResample => {
                            if asset.fps > 65.0 { 3 } else { 1 }
                        }
                        ResampleMode::ForceResample
                        | ResampleMode::WeightedBlend
                        | ResampleMode::InterpolateBlend
                        | ResampleMode::OpticalFlow => clip.blend_frames.clamp(2, 4),
                    }
                } else {
                    1
                };
                let raw = self.frame_cache.get_or_request(
                    asset,
                    src_t,
                    pw,
                    ph,
                    blend_n,
                    self.is_playing && (self.shuttle_rate - 1.0).abs() < 0.05,
                    clip.speed,
                )?;
                let processed = apply_live_clip_fx(&raw, clip, local_t, self.bypass_fx);
                if self.split_compare {
                    let mut split = processed;
                    let half = pw / 2;
                    for y in 0..ph {
                        for x in 0..half {
                            *split.get_pixel_mut(x, y) = *raw.get_pixel(x, y);
                        }
                        *split.get_pixel_mut(half, y) = Rgba([0, 185, 255, 255]);
                    }
                    Some(split)
                } else {
                    Some(processed)
                }
            };

            if active.len() >= 2 && self.project.auto_crossfade {
                let c1 = active[0];
                let c2 = active[1];
                let overlap_len = (c1.end_sec() - c2.start_sec).max(0.01);
                let frac = ((t - c2.start_sec) / overlap_len).clamp(0.0, 1.0) as f32;
                if let (Some(f1), Some(f2)) = (render_single(c1), render_single(c2)) {
                    let blended = match c2.transition {
                        TransitionKind::FadeBlack => {
                            let black = RgbaImage::from_pixel(pw, ph, Rgba([0, 0, 0, 255]));
                            if frac < 0.5 {
                                blend_frames(&f1, &black, frac * 2.0)
                            } else {
                                blend_frames(&black, &f2, (frac - 0.5) * 2.0)
                            }
                        }
                        TransitionKind::FlashWhite => {
                            let white = RgbaImage::from_pixel(pw, ph, Rgba([255, 255, 255, 255]));
                            if frac < 0.5 {
                                blend_frames(&f1, &white, frac * 2.0)
                            } else {
                                blend_frames(&white, &f2, (frac - 0.5) * 2.0)
                            }
                        }
                        TransitionKind::WipeLeft => {
                            let mut out = f1.clone();
                            let cut = ((1.0 - frac) * pw as f32) as u32;
                            for y in 0..ph {
                                for x in cut..pw {
                                    *out.get_pixel_mut(x, y) = *f2.get_pixel(x, y);
                                }
                            }
                            out
                        }
                        TransitionKind::WipeRight => {
                            let mut out = f1.clone();
                            let cut = (frac * pw as f32) as u32;
                            for y in 0..ph {
                                for x in 0..cut.min(pw) {
                                    *out.get_pixel_mut(x, y) = *f2.get_pixel(x, y);
                                }
                            }
                            out
                        }
                        TransitionKind::IrisCircle => {
                            let mut out = f1.clone();
                            let cx = pw as f32 * 0.5;
                            let cy = ph as f32 * 0.5;
                            let max_r = (cx * cx + cy * cy).sqrt();
                            let r2 = (frac * max_r) * (frac * max_r);
                            for y in 0..ph {
                                let dy = y as f32 - cy;
                                for x in 0..pw {
                                    let dx = x as f32 - cx;
                                    if dx * dx + dy * dy <= r2 {
                                        *out.get_pixel_mut(x, y) = *f2.get_pixel(x, y);
                                    }
                                }
                            }
                            out
                        }
                        TransitionKind::DiagonalWipe => {
                            let mut out = f1.clone();
                            let w_f = pw.max(1) as f32;
                            let h_f = ph.max(1) as f32;
                            for y in 0..ph {
                                let ny = y as f32 / h_f;
                                for x in 0..pw {
                                    let nx = x as f32 / w_f;
                                    if (nx + ny) * 0.5 <= frac {
                                        *out.get_pixel_mut(x, y) = *f2.get_pixel(x, y);
                                    }
                                }
                            }
                            out
                        }
                        TransitionKind::Crossfade
                        | TransitionKind::ZoomSlide
                        | TransitionKind::ZoomBlur => blend_frames(&f1, &f2, frac),
                    };
                    composite_over(&mut canvas, &blended, tr.level);
                }
            } else if let Some(frame) = render_single(active[0]) {
                let op = if active[0].text_gen.is_some() || active[0].solid_color.is_some() {
                    1.0
                } else {
                    active[0].opacity * tr.level
                };
                composite_over(&mut canvas, &frame, op);
            }
        }

        canvas
    }

    fn upload_new_filmstrips(&mut self, ctx: &egui::Context) {
        let mut raw = self.filmstrips_raw.lock().unwrap();
        let keys: Vec<u64> = raw.keys().copied().collect();
        for aid in keys {
            if let Some(imgs) = raw.remove(&aid) {
                let texs: Vec<egui::TextureHandle> = imgs
                    .into_iter()
                    .enumerate()
                    .map(|(i, img)| {
                        let ci = egui::ColorImage::from_rgba_unmultiplied(
                            [img.width() as usize, img.height() as usize],
                            img.as_raw(),
                        );
                        ctx.load_texture(
                            format!("strip_{aid}_{i}"),
                            ci,
                            egui::TextureOptions::LINEAR,
                        )
                    })
                    .collect();
                self.filmstrip_tex.insert(aid, texs);
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let want_kb = ctx.wants_keyboard_input();
        let (ctrl, shift, alt) = ctx.input(|i| {
            (
                i.modifiers.ctrl || i.modifiers.command,
                i.modifiers.shift,
                i.modifiers.alt,
            )
        });

        // Escape always closes modals / releases text focus
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.show_shortcuts_modal = false;
            self.show_props_modal = false;
            self.show_render_modal = false;
            ctx.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
            return;
        }

        // Alt+Enter -> Project Properties modal
        if alt && !ctrl && ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
            self.show_props_modal = true;
            return;
        }

        // Global Ctrl shortcuts that work even with focus
        if ctrl && !alt {
            if ctx.input(|i| i.key_pressed(egui::Key::M)) {
                self.show_render_modal = true;
                return;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::S)) {
                self.save_project_file(shift);
                return;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::O)) {
                if shift {
                    self.open_import_dialog(true);
                } else if let Some(p) = rfd::FileDialog::new()
                    .add_filter("Regas Project", &["regas"])
                    .pick_file()
                {
                    self.load_project_file(&p);
                }
                return;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Q)) {
                if shift {
                    self.insert_video_track();
                } else {
                    self.insert_audio_track();
                }
                return;
            }
            if shift && ctx.input(|i| i.key_pressed(egui::Key::X)) {
                self.project.auto_crossfade = !self.project.auto_crossfade;
                self.set_status(
                    format!(
                        "Automatic Crossfades: {}",
                        if self.project.auto_crossfade { "ON" } else { "OFF" }
                    ),
                    false,
                );
                return;
            }
            if !shift && ctx.input(|i| i.key_pressed(egui::Key::L)) {
                self.project.auto_ripple = !self.project.auto_ripple;
                self.set_status(
                    format!(
                        "Auto-Ripple: {}",
                        if self.project.auto_ripple { "ON" } else { "OFF" }
                    ),
                    false,
                );
                return;
            }
        }

        if want_kb {
            return;
        }

        // Ctrl shortcuts when not typing in a text field
        if ctrl && !alt {
            if ctx.input(|i| i.key_pressed(egui::Key::Z)) {
                if shift {
                    self.redo();
                } else {
                    self.undo();
                }
                return;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Y)) {
                self.redo();
                return;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Delete)) {
                self.delete_selected_clip(true);
                return;
            }
            if !shift && ctx.input(|i| i.key_pressed(egui::Key::C)) {
                self.copy_selected_clip();
                return;
            }
            if !shift && ctx.input(|i| i.key_pressed(egui::Key::X)) {
                self.cut_selected_clip();
                return;
            }
            if !shift && ctx.input(|i| i.key_pressed(egui::Key::V)) {
                self.paste_clip_at_playhead();
                return;
            }
            if !shift && ctx.input(|i| i.key_pressed(egui::Key::D)) {
                self.duplicate_selected_clip();
                return;
            }
            if !shift && ctx.input(|i| i.key_pressed(egui::Key::A)) {
                self.select_all_clips();
                return;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
                self.seek_to((self.playhead_sec - 1.0).max(0.0));
                return;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
                self.seek_to(self.playhead_sec + 1.0);
                return;
            }
            if shift && ctx.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                let dur = self.project.timeline_duration().max(1.0);
                let fit = ((self.last_lane_width - 24.0) / dur as f32).clamp(8.0, 400.0);
                self.px_per_sec = fit;
                self.scroll_x_sec = 0.0;
                self.set_status("Zoomed to fit full timeline (Ctrl+Shift+Up)", false);
                return;
            }
            if shift && ctx.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
                self.px_per_sec = 55.0;
                self.set_status("Reset timeline zoom (Ctrl+Shift+Down)", false);
                return;
            }
            return;
        }

        // Alt+Left / Alt+Right -> Step single frame
        if alt && !ctrl {
            let step = 1.0 / self.project.fps.max(1.0);
            if ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
                self.seek_to((self.playhead_sec - step).max(0.0));
                return;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
                self.seek_to(self.playhead_sec + step);
                return;
            }
            return;
        }

        // Shift+B -> Toggle Bypass Video FX
        if shift && !ctrl && !alt && ctx.input(|i| i.key_pressed(egui::Key::B)) {
            self.bypass_fx = !self.bypass_fx;
            self.set_status(
                format!("Video FX Bypass: {}", if self.bypass_fx { "ON" } else { "OFF" }),
                false,
            );
            return;
        }

        if shift {
            return;
        }

        // Authentic VEGAS Pro single-key bindings
        let step = 1.0 / self.project.fps.max(1.0);
        if ctx.input(|i| i.key_pressed(egui::Key::Space)) {
            if self.is_playing {
                self.stop_playback();
            } else {
                self.toggle_play();
            }
        } else if ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
            self.toggle_play();
        } else if ctx.input(|i| i.key_pressed(egui::Key::S)) {
            self.split_at_playhead();
        } else if ctx.input(|i| i.key_pressed(egui::Key::Delete)) {
            self.delete_selected_clip(self.project.auto_ripple);
        } else if ctx.input(|i| i.key_pressed(egui::Key::U)) {
            self.ungroup_selected();
        } else if ctx.input(|i| i.key_pressed(egui::Key::G)) {
            self.group_selected_clips();
        } else if ctx.input(|i| i.key_pressed(egui::Key::M)) {
            self.insert_marker_at_playhead();
        } else if ctx.input(|i| i.key_pressed(egui::Key::I)) {
            self.project.loop_in_sec = self.playhead_sec;
            if self.project.loop_out_sec <= self.project.loop_in_sec {
                self.project.loop_out_sec = self.project.timeline_duration();
            }
            self.set_status(
                format!("Set Loop In at {:.2}s (I)", self.project.loop_in_sec),
                false,
            );
        } else if ctx.input(|i| i.key_pressed(egui::Key::O)) {
            self.project.loop_out_sec = self.playhead_sec;
            if self.project.loop_out_sec < self.project.loop_in_sec {
                self.project.loop_in_sec = 0.0;
            }
            self.set_status(
                format!("Set Loop Out at {:.2}s (O)", self.project.loop_out_sec),
                false,
            );
        } else if ctx.input(|i| i.key_pressed(egui::Key::Q)) {
            self.project.loop_enabled = !self.project.loop_enabled;
            self.set_status(
                format!(
                    "Loop Playback: {}",
                    if self.project.loop_enabled { "ON" } else { "OFF" }
                ),
                false,
            );
        } else if ctx.input(|i| i.key_pressed(egui::Key::F8)) {
            self.project.snapping = !self.project.snapping;
            self.set_status(
                format!("Snapping: {}", if self.project.snapping { "ON" } else { "OFF" }),
                false,
            );
        } else if ctx.input(|i| i.key_pressed(egui::Key::J)) {
            self.is_playing = true;
            self.shuttle_rate = (self.shuttle_rate - 1.0).clamp(-4.0, -1.0);
            self.audio.stop();
        } else if ctx.input(|i| i.key_pressed(egui::Key::K)) {
            self.stop_playback();
        } else if ctx.input(|i| i.key_pressed(egui::Key::L)) {
            self.is_playing = true;
            self.shuttle_rate = if self.shuttle_rate < 1.0 {
                1.0
            } else {
                (self.shuttle_rate * 2.0).min(4.0)
            };
            if (self.shuttle_rate - 1.0).abs() < 0.01 {
                self.audio.play_from(&self.project, self.playhead_sec);
            } else {
                self.audio.stop();
            }
        } else if ctx.input(|i| i.key_pressed(egui::Key::Home) || i.key_pressed(egui::Key::W)) {
            self.seek_to(0.0);
        } else if ctx.input(|i| i.key_pressed(egui::Key::End)) {
            let d = self.project.timeline_duration();
            self.seek_to(d);
        } else if ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
            self.seek_to((self.playhead_sec - step).max(0.0));
        } else if ctx.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
            self.seek_to(self.playhead_sec + step);
        } else if ctx.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
            self.px_per_sec = (self.px_per_sec * 1.25).clamp(8.0, 400.0);
        } else if ctx.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
            self.px_per_sec = (self.px_per_sec / 1.25).clamp(8.0, 400.0);
        } else if ctx.input(|i| i.key_pressed(egui::Key::PageUp)) {
            let page_sec = (self.last_lane_width / self.px_per_sec.max(1.0)) as f64 * 0.8;
            self.scroll_x_sec = (self.scroll_x_sec - page_sec).max(0.0);
        } else if ctx.input(|i| i.key_pressed(egui::Key::PageDown)) {
            let page_sec = (self.last_lane_width / self.px_per_sec.max(1.0)) as f64 * 0.8;
            self.scroll_x_sec = (self.scroll_x_sec + page_sec).max(0.0);
        } else {
            // 1..9 -> Jump directly to Marker 1..9
            let num_keys = [
                egui::Key::Num1,
                egui::Key::Num2,
                egui::Key::Num3,
                egui::Key::Num4,
                egui::Key::Num5,
                egui::Key::Num6,
                egui::Key::Num7,
                egui::Key::Num8,
                egui::Key::Num9,
            ];
            for (idx, k) in num_keys.iter().enumerate() {
                if ctx.input(|i| i.key_pressed(*k)) {
                    if let Some(m) = self.project.markers.get(idx).cloned() {
                        self.seek_to(m.time_sec);
                        self.set_status(
                            format!("Jumped to Marker {} ({:.2}s)", idx + 1, m.time_sec),
                            false,
                        );
                    }
                    break;
                }
            }
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if !dropped.is_empty() {
            self.import_media_paths(&dropped, true);
        }
    }
}

impl eframe::App for RegasApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_async_probes();
        self.upload_new_filmstrips(ctx);
        self.handle_dropped_files(ctx);
        self.handle_shortcuts(ctx);

        // Advance playback clock
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame_instant).as_secs_f64().min(0.1);
        self.last_frame_instant = now;

        if self.is_playing {
            self.playhead_sec += dt * self.shuttle_rate;
            let max_end = if self.project.loop_enabled
                && self.project.loop_out_sec > self.project.loop_in_sec + 0.1
            {
                self.project.loop_out_sec
            } else {
                self.project.timeline_duration()
            };
            if self.playhead_sec >= max_end {
                if self.project.loop_enabled && self.project.loop_out_sec > self.project.loop_in_sec
                {
                    self.playhead_sec = self.project.loop_in_sec;
                    if (self.shuttle_rate - 1.0).abs() < 0.05 {
                        self.audio.play_from(&self.project, self.playhead_sec);
                    }
                } else {
                    self.playhead_sec = max_end;
                    self.stop_playback();
                }
            } else if self.playhead_sec < 0.0 {
                self.playhead_sec = 0.0;
                self.stop_playback();
            }
            ctx.request_repaint();
        }

        // Keep repainting while background render job or VEGAS background jobs are running
        if let Some(ref job) = self.render_job {
            if job.status.lock().unwrap().active {
                ctx.request_repaint();
            }
        }
        let bg_snap = self.bg_progress.lock().unwrap().clone();
        if bg_snap.active {
            ctx.request_repaint();
        }

        self.audio
            .sample_meter(&self.project, self.playhead_sec, self.is_playing);

        // Update GPU GLSL preview uniforms (or CPU fallback texture)
        if self.gpu_preview.is_some() {
            self.update_gpu_preview_uniforms();
        } else {
            let should_refresh_preview = self.preview_tex.is_none()
                || self.is_playing
                || self.last_preview_refresh.elapsed().as_millis() >= 45;
            if should_refresh_preview {
                self.last_preview_refresh = Instant::now();
                let (pw, ph) = self.preview_quality.dims();
                let frame_img = self.compose_preview_frame(pw, ph);
                let ci = egui::ColorImage::from_rgba_unmultiplied(
                    [frame_img.width() as usize, frame_img.height() as usize],
                    frame_img.as_raw(),
                );
                if let Some(tex) = &mut self.preview_tex {
                    tex.set(ci, egui::TextureOptions::LINEAR);
                } else {
                    self.preview_tex = Some(ctx.load_texture(
                        "regas_preview",
                        ci,
                        egui::TextureOptions::LINEAR,
                    ));
                }
            }
        }

        // ============================================================
        // 1. VEGAS PRO 22 TOP MENU BAR (24px, #1F1F1F)
        // ============================================================
        egui::TopBottomPanel::top("vegas_menu")
            .exact_height(24.0)
            .frame(
                egui::Frame::NONE
                    .fill(BG_MENU)
                    .inner_margin(egui::Margin::symmetric(6, 1)),
            )
            .show(ctx, |ui| self.ui_menu_bar(ui));

        // ============================================================
        // 2. SLIM TOP ICON TOOLBAR (28px, #262626) — Compact vector icons ONLY
        // ============================================================
        egui::TopBottomPanel::top("vegas_toolbar")
            .exact_height(28.0)
            .frame(
                egui::Frame::NONE
                    .fill(BG_TOOLBAR)
                    .stroke(Stroke::new(1.0_f32, BORDER_COL))
                    .inner_margin(egui::Margin::symmetric(6, 2)),
            )
            .show(ctx, |ui| self.ui_toolbar(ui));

        // ============================================================
        // 3. BOTTOM-MOST FULL-WIDTH VEGAS STATUS & PROGRESS BAR (24px)
        // ============================================================
        egui::TopBottomPanel::bottom("vegas_status")
            .exact_height(24.0)
            .frame(
                egui::Frame::NONE
                    .fill(BG_MENU)
                    .stroke(Stroke::new(1.0_f32, BORDER_COL))
                    .inner_margin(egui::Margin::symmetric(8, 2)),
            )
            .show(ctx, |ui| self.ui_status_bar(ui, &bg_snap));

        // ============================================================
        // 4. BOTTOM TIMELINE TOOLBAR (28px): Master Bus | Transport + Edit + Zoom
        // ============================================================
        egui::TopBottomPanel::bottom("vegas_tl_toolbar")
            .exact_height(28.0)
            .frame(
                egui::Frame::NONE
                    .fill(BG_TOOLBAR)
                    .stroke(Stroke::new(1.0_f32, BORDER_COL)),
            )
            .show(ctx, |ui| self.ui_timeline_bottom_bar(ui));

        // ============================================================
        // 5. LOWER DECK (~44% HEIGHT) — EXACT VEGAS PRO 22 TIMELINE
        // ============================================================
        let screen_h = ctx.screen_rect().height().max(600.0);
        egui::TopBottomPanel::bottom("vegas_timeline_dock_v2")
            .resizable(true)
            .default_height((screen_h * 0.43).clamp(240.0, 440.0))
            .min_height(190.0)
            .max_height(screen_h * 0.62)
            .frame(
                egui::Frame::NONE
                    .fill(BG_DOCK)
                    .stroke(Stroke::new(1.0_f32, BORDER_COL)),
            )
            .show(ctx, |ui| self.ui_timeline_dock(ui));

        // ============================================================
        // 6. UPPER-LEFT (~52% WIDTH) — VEGAS 22 DOCK WITH BOTTOM TABS
        // ============================================================
        let screen_w = ctx.screen_rect().width().max(900.0);
        egui::SidePanel::left("vegas_left_dock_v2")
            .resizable(true)
            .default_width((screen_w * 0.52).clamp(430.0, 860.0))
            .min_width(360.0)
            .max_width(screen_w * 0.66)
            .frame(
                egui::Frame::NONE
                    .fill(BG_DOCK)
                    .stroke(Stroke::new(1.0_f32, BORDER_COL)),
            )
            .show(ctx, |ui| self.ui_left_dock(ui));

        // ============================================================
        // 7. UPPER-RIGHT (~48% WIDTH) — VEGAS 22 VIDEO PREVIEW WINDOW
        // ============================================================
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(BG_DOCK))
            .show(ctx, |ui| self.ui_video_preview(ui));

        // Modals
        if self.show_props_modal {
            self.ui_project_properties_modal(ctx);
        }
        if self.show_render_modal {
            self.ui_render_as_modal(ctx);
        }
        if self.show_shortcuts_modal {
            self.ui_shortcuts_modal(ctx);
        }

        // Commit undo after mouse release on slider edits
        if !ctx.input(|i| i.pointer.any_down()) && self.drag_clip.is_none() {
            if self.project != self.committed_project && !ctx.wants_keyboard_input() {
                self.push_undo();
            }
        }
    }
}

impl RegasApp {
    fn ui_menu_bar(&mut self, ui: &mut egui::Ui) {
        egui::menu::bar(ui, |ui| {
            ui.menu_button("File", |ui| {
                if menu_item(ui, "New Project", "") {
                    self.new_project();
                    ui.close_menu();
                }
                if menu_item(ui, "Open Project (.regas)...", "Ctrl+O") {
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter("Regas Project", &["regas"])
                        .pick_file()
                    {
                        self.load_project_file(&p);
                    }
                    ui.close_menu();
                }
                if menu_item(ui, "Import Media...", "Ctrl+Shift+O") {
                    self.open_import_dialog(true);
                    ui.close_menu();
                }
                ui.separator();
                if menu_item(ui, "Save", "Ctrl+S") {
                    self.save_project_file(false);
                    ui.close_menu();
                }
                if menu_item(ui, "Save As...", "Ctrl+Shift+S") {
                    self.save_project_file(true);
                    ui.close_menu();
                }
                ui.separator();
                if menu_item(ui, "Properties...", "Alt+Enter") {
                    self.show_props_modal = true;
                    ui.close_menu();
                }
                if menu_item(ui, "Render As...", "Ctrl+M") {
                    self.show_render_modal = true;
                    ui.close_menu();
                }
            });

            ui.menu_button("Edit", |ui| {
                if menu_item(ui, "Undo", "Ctrl+Z") {
                    self.undo();
                    ui.close_menu();
                }
                if menu_item(ui, "Redo", "Ctrl+Y") {
                    self.redo();
                    ui.close_menu();
                }
                ui.separator();
                if menu_item(ui, "Cut", "Ctrl+X") {
                    self.cut_selected_clip();
                    ui.close_menu();
                }
                if menu_item(ui, "Copy", "Ctrl+C") {
                    self.copy_selected_clip();
                    ui.close_menu();
                }
                if menu_item(ui, "Paste", "Ctrl+V") {
                    self.paste_clip_at_playhead();
                    ui.close_menu();
                }
                if menu_item(ui, "Duplicate Event", "Ctrl+D") {
                    self.duplicate_selected_clip();
                    ui.close_menu();
                }
                ui.separator();
                if menu_item(ui, "Split Event at Cursor", "S") {
                    self.split_at_playhead();
                    ui.close_menu();
                }
                if menu_item(ui, "Delete Event", "Del") {
                    self.delete_selected_clip(false);
                    ui.close_menu();
                }
                if menu_item(ui, "Ripple Delete", "Ctrl+Del") {
                    self.delete_selected_clip(true);
                    ui.close_menu();
                }
                ui.separator();
                if menu_item(ui, "Select All Events", "Ctrl+A") {
                    self.select_all_clips();
                    ui.close_menu();
                }
                if menu_item(ui, "Group Selected Clips", "G") {
                    self.group_selected_clips();
                    ui.close_menu();
                }
                if menu_item(ui, "Ungroup Selected", "U") {
                    self.ungroup_selected();
                    ui.close_menu();
                }
            });

            ui.menu_button("View", |ui| {
                for (tab, lbl) in [
                    (LeftDockTab::Explorer, "Explorer"),
                    (LeftDockTab::ProjectMedia, "Project Media"),
                    (LeftDockTab::VideoFx, "Video FX"),
                    (LeftDockTab::MediaGenerator, "Media Generator"),
                    (LeftDockTab::Transitions, "Transitions"),
                    (LeftDockTab::ProjectNotes, "Project Notes"),
                ] {
                    if ui.selectable_label(self.left_tab == tab, lbl).clicked() {
                        self.left_tab = tab;
                        ui.close_menu();
                    }
                }
                ui.separator();
                ui.checkbox(&mut self.show_safe_grid, "Safe Area Grid");
                ui.checkbox(&mut self.split_compare, "Split-Screen Compare");
                ui.separator();
                if menu_item(ui, "Keyboard Shortcuts...", "") {
                    self.show_shortcuts_modal = true;
                    ui.close_menu();
                }
            });

            ui.menu_button("Insert", |ui| {
                if menu_item(ui, "Video Track", "Ctrl+Shift+Q") {
                    self.insert_video_track();
                    ui.close_menu();
                }
                if menu_item(ui, "Audio Track", "Ctrl+Q") {
                    self.insert_audio_track();
                    ui.close_menu();
                }
                ui.separator();
                if menu_item(ui, "Text Overlay Event", "") {
                    let cid = self.project.alloc_id();
                    let clip = ClipEvent::new_text(cid, "Title Overlay", self.playhead_sec, 3.0);
                    if let Some(tr) = self
                        .project
                        .tracks
                        .iter_mut()
                        .find(|t| t.kind == TrackKind::Video)
                    {
                        tr.clips.push(clip);
                        self.select_single_clip(cid);
                        self.left_tab = LeftDockTab::MediaGenerator;
                        self.push_undo();
                    }
                    ui.close_menu();
                }
                if menu_item(ui, "Marker", "M") {
                    self.insert_marker_at_playhead();
                    ui.close_menu();
                }
            });

            ui.menu_button("Tools", |ui| {
                if menu_item(ui, "Render As...", "Ctrl+M") {
                    self.show_render_modal = true;
                    ui.close_menu();
                }
                ui.separator();
                if menu_item(ui, "Split All Tracks at Cursor", "") {
                    self.split_all_tracks_at_cursor();
                    ui.close_menu();
                }
                if menu_item(ui, "Select Loop Region Around Clip", "") {
                    self.select_loop_around_selected_clip();
                    ui.close_menu();
                }
                if menu_item(ui, "Clear Loop Region", "") {
                    self.clear_loop_region();
                    ui.close_menu();
                }
                ui.separator();
                if menu_item(ui, "Clean Unused Media", "") {
                    self.clean_unused_media();
                    ui.close_menu();
                }
                if menu_item(ui, "Clear GPU Proxy Cache", "") {
                    self.clear_gpu_proxy_cache();
                    ui.close_menu();
                }
            });

            ui.menu_button("Options", |ui| {
                if menu_item(ui, "Project Properties...", "Alt+Enter") {
                    self.show_props_modal = true;
                    ui.close_menu();
                }
                ui.separator();
                ui.checkbox(&mut self.project.snapping, "Enable Snapping (F8)");
                ui.checkbox(
                    &mut self.project.auto_crossfade,
                    "Automatic Crossfades (Ctrl+Shift+X)",
                );
                ui.checkbox(&mut self.project.auto_ripple, "Auto-Ripple (Ctrl+L)");
                ui.checkbox(&mut self.preview_blend_enabled, "Live Frame Blending Preview");
                ui.separator();
                if ui.button("Locate ffmpeg.exe...").clicked() {
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter("FFmpeg Executable", &["exe"])
                        .pick_file()
                    {
                        let ffprobe = p
                            .parent()
                            .map(|d| {
                                d.join(if cfg!(windows) {
                                    "ffprobe.exe"
                                } else {
                                    "ffprobe"
                                })
                            })
                            .filter(|q| q.is_file());
                        self.bins.ffmpeg = Some(p.clone());
                        if ffprobe.is_some() {
                            self.bins.ffprobe = ffprobe;
                        }
                        self.frame_cache = AsyncFrameCache::new(self.bins.ffmpeg.clone());
                        self.set_status(format!("FFmpeg set to {}", p.display()), false);
                    }
                    ui.close_menu();
                }
            });

            ui.menu_button("Help", |ui| {
                if ui.button("VEGAS Keyboard Shortcuts...").clicked() {
                    self.show_shortcuts_modal = true;
                    ui.close_menu();
                }
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(format!("REGAS  |  {}", self.project.name))
                        .size(11.0)
                        .color(Color32::from_rgb(175, 175, 175)),
                );
            });
        });
    }

    fn ui_toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            if icon_button(ui, VegasIcon::NewProject, "New Project").clicked() {
                self.new_project();
            }
            if icon_button(ui, VegasIcon::OpenProject, "Open Project (Ctrl+O)").clicked() {
                if let Some(p) = rfd::FileDialog::new()
                    .add_filter("Regas Project", &["regas"])
                    .pick_file()
                {
                    self.load_project_file(&p);
                }
            }
            if icon_button(ui, VegasIcon::Save, "Save Project (Ctrl+S)").clicked() {
                self.save_project_file(false);
            }
            if icon_button(ui, VegasIcon::Gear, "Project Properties (Alt+Enter)").clicked() {
                self.show_props_modal = true;
            }
            ui.separator();

            if icon_button_enabled(
                ui,
                !self.undo_stack.is_empty(),
                VegasIcon::Undo,
                "Undo (Ctrl+Z)",
            )
            .clicked()
            {
                self.undo();
            }
            if icon_button_enabled(
                ui,
                !self.redo_stack.is_empty(),
                VegasIcon::Redo,
                "Redo (Ctrl+Y)",
            )
            .clicked()
            {
                self.redo();
            }
            ui.separator();

            if icon_button(ui, VegasIcon::Split, "Split Event at Playhead (S)").clicked() {
                self.split_at_playhead();
            }
            if icon_button(ui, VegasIcon::Trash, "Delete Selected Event (Del)").clicked() {
                self.delete_selected_clip(self.project.auto_ripple);
            }
            if icon_button(ui, VegasIcon::Ungroup, "Ungroup Linked Events (U)").clicked() {
                self.ungroup_selected();
            }
            ui.separator();

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_text_button(
                    ui,
                    VegasIcon::Render,
                    "Render As...",
                    "Render Video (Ctrl+M)",
                    VEGAS_BLUE,
                )
                .clicked()
                {
                    self.show_render_modal = true;
                }
            });
        });
    }

    fn ui_status_bar(&mut self, ui: &mut egui::Ui, bg: &BackgroundProgress) {
        ui.horizontal_centered(|ui| {
            if bg.active {
                // Crisp VEGAS-style bottom-left progress bar!
                let (bar_rect, _) =
                    ui.allocate_exact_size(Vec2::new(190.0, 12.0), egui::Sense::hover());
                let p = ui.painter();
                p.rect_filled(bar_rect, 1.5, Color32::from_rgb(20, 20, 20));
                let fill_w = (bar_rect.width() * bg.progress.clamp(0.0, 1.0)).max(2.0);
                let fill_rect = Rect::from_min_size(bar_rect.min, Vec2::new(fill_w, bar_rect.height()));
                p.rect_filled(fill_rect, 1.5, VEGAS_PROG_BLUE);
                p.rect_stroke(
                    bar_rect,
                    1.5,
                    Stroke::new(1.0_f32, Color32::from_rgb(64, 64, 64)),
                    egui::StrokeKind::Inside,
                );
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(&bg.label)
                        .size(11.0)
                        .color(Color32::from_rgb(218, 224, 232)),
                );
            } else {
                let col = if self.status_is_error {
                    Color32::from_rgb(245, 105, 105)
                } else {
                    Color32::from_rgb(196, 196, 196)
                };
                let text = if !self.status_is_error
                    && (bg.label.starts_with("GPU preview proxy") || bg.label.starts_with("60fps"))
                    && self.status_msg.starts_with("Imported ")
                {
                    &bg.label
                } else {
                    &self.status_msg
                };
                ui.label(egui::RichText::new(text).size(11.0).color(col));
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "Project: {}x{}x32, {:.3}p  |  240->60fps Frame Blend  |  RTX CUDA/NVENC",
                        self.project.width, self.project.height, self.project.fps
                    ))
                    .size(11.0)
                    .color(Color32::from_rgb(152, 152, 152)),
                );
            });
        });
    }

    // =========================================================================
    // UPPER-LEFT VEGAS 22 DOCK (WITH AUTHENTIC BOTTOM TABS!)
    // =========================================================================
    fn ui_left_dock(&mut self, ui: &mut egui::Ui) {
        let total_h = ui.available_height();
        let tab_bar_h = 26.0_f32;
        let body_h = (total_h - tab_bar_h).max(60.0);
        let full_w = ui.available_width();

        ui.spacing_mut().item_spacing.y = 0.0;

        // Content body
        ui.allocate_ui_with_layout(
            Vec2::new(full_w, body_h),
            egui::Layout::top_down(egui::Align::LEFT),
            |ui| {
                ui.set_min_size(Vec2::new(full_w, body_h));
                ui.set_max_size(Vec2::new(full_w, body_h));
                match self.left_tab {
                    LeftDockTab::Explorer => self.ui_tab_explorer(ui, body_h),
                    LeftDockTab::ProjectMedia => self.ui_tab_project_media(ui, body_h),
                    LeftDockTab::VideoFx => self.ui_tab_video_fx(ui, body_h),
                    LeftDockTab::MediaGenerator => self.ui_tab_generators(ui, body_h),
                    LeftDockTab::Transitions => self.ui_tab_transitions(ui, body_h),
                    LeftDockTab::ProjectNotes => self.ui_tab_project_notes(ui, body_h),
                }
            },
        );

        // VEGAS 22 Bottom Tab Strip
        egui::Frame::NONE
            .fill(Color32::from_rgb(26, 26, 26))
            .stroke(Stroke::new(1.0_f32, BORDER_COL))
            .show(ui, |ui| {
                ui.set_min_size(Vec2::new(full_w, tab_bar_h));
                ui.set_max_size(Vec2::new(full_w, tab_bar_h));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 1.0;
                    let tabs = [
                        (LeftDockTab::Explorer, "Explorer"),
                        (LeftDockTab::ProjectMedia, "Project Media"),
                        (LeftDockTab::VideoFx, "Video FX"),
                        (LeftDockTab::MediaGenerator, "Media Generator"),
                        (LeftDockTab::Transitions, "Transitions"),
                        (LeftDockTab::ProjectNotes, "Project Notes"),
                    ];
                    for (tab, label) in tabs {
                        let active = self.left_tab == tab;
                        if paint_bottom_tab(ui, label, active, tab_bar_h - 1.0).clicked() {
                            self.left_tab = tab;
                        }
                    }
                });
            });
    }

    fn ui_tab_project_media(&mut self, ui: &mut egui::Ui, body_h: f32) {
        let top_bar_h = 28.0_f32;
        let meta_h = 36.0_f32;
        let mid_h = (body_h - top_bar_h - meta_h).max(40.0);
        let full_w = ui.available_width();

        // Top mini toolbar (fixed 28px height — never steals vertical space!)
        egui::Frame::NONE
            .fill(BG_TOOLBAR)
            .stroke(Stroke::new(1.0_f32, BORDER_COL))
            .inner_margin(egui::Margin::symmetric(6, 2))
            .show(ui, |ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new((full_w - 12.0).max(100.0), top_bar_h - 4.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        if icon_text_button(
                            ui,
                            VegasIcon::ImportMedia,
                            "Import Media...",
                            "Import Video, Audio, or Image files (Ctrl+Shift+O)",
                            Color32::from_rgb(50, 50, 50),
                        )
                        .clicked()
                        {
                            self.open_import_dialog(false);
                        }
                        if let Some(aid) = self.selected_asset_id {
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new("+ Add").size(11.0).color(Color32::WHITE),
                                    )
                                    .fill(VEGAS_BLUE),
                                )
                                .on_hover_text("Add selected media to timeline at playhead")
                                .clicked()
                            {
                                self.add_asset_to_timeline(aid, self.playhead_sec);
                            }
                            if icon_button(
                                ui,
                                VegasIcon::Trash,
                                "Remove selected media from project",
                            )
                            .clicked()
                            {
                                self.remove_asset_by_id(aid);
                            }
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let bin_name = match self.media_bin {
                                MediaBinFilter::All => "All Media",
                                MediaBinFilter::Video => "Video",
                                MediaBinFilter::Audio => "Audio",
                                MediaBinFilter::Images => "Images",
                            };
                            ui.label(
                                egui::RichText::new(format!(
                                    "{}  |  {} item(s)",
                                    bin_name,
                                    self.project.assets.len()
                                ))
                                .size(11.0)
                                .color(Color32::from_rgb(160, 160, 160)),
                            );
                        });
                    },
                );
            });

        // Split Body: Left Bins Sidebar (112px) | Right Visual 16:9 Thumbnail Grid
        let bin_w = 112.0_f32;
        let grid_w = (full_w - bin_w).max(120.0);

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;

            // Left Bins Sidebar
            egui::Frame::NONE
                .fill(Color32::from_rgb(28, 28, 28))
                .stroke(Stroke::new(1.0_f32, BORDER_COL))
                .inner_margin(egui::Margin::symmetric(5, 6))
                .show(ui, |ui| {
                    ui.set_min_size(Vec2::new(bin_w - 10.0, mid_h - 12.0));
                    ui.set_max_size(Vec2::new(bin_w - 10.0, mid_h - 12.0));
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(
                            egui::RichText::new("Media Bins")
                                .size(10.5)
                                .strong()
                                .color(Color32::from_rgb(155, 155, 155)),
                        );
                        ui.add_space(3.0);

                        let cnt_all = self.project.assets.len();
                        let cnt_vid = self
                            .project
                            .assets
                            .iter()
                            .filter(|a| a.kind == MediaKind::Video)
                            .count();
                        let cnt_aud = self
                            .project
                            .assets
                            .iter()
                            .filter(|a| a.kind == MediaKind::Audio)
                            .count();
                        let cnt_img = self
                            .project
                            .assets
                            .iter()
                            .filter(|a| a.kind == MediaKind::Image)
                            .count();

                        for (flt, lbl, cnt) in [
                            (MediaBinFilter::All, "All Media", cnt_all),
                            (MediaBinFilter::Video, "Video", cnt_vid),
                            (MediaBinFilter::Audio, "Audio", cnt_aud),
                            (MediaBinFilter::Images, "Images", cnt_img),
                        ] {
                            let active = self.media_bin == flt;
                            if sidebar_row(ui, &format!("{lbl} ({cnt})"), active).clicked() {
                                self.media_bin = flt;
                            }
                        }
                    });
                });

            // Right Visual 16:9 Thumbnail Grid
            egui::Frame::NONE
                .fill(BG_MATTE)
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_min_size(Vec2::new(grid_w - 16.0, mid_h - 16.0));
                    ui.set_max_size(Vec2::new(grid_w - 16.0, mid_h - 16.0));

                    let filtered: Vec<MediaAsset> = self
                        .project
                        .assets
                        .iter()
                        .filter(|a| match self.media_bin {
                            MediaBinFilter::All => true,
                            MediaBinFilter::Video => a.kind == MediaKind::Video,
                            MediaBinFilter::Audio => a.kind == MediaKind::Audio,
                            MediaBinFilter::Images => a.kind == MediaKind::Image,
                        })
                        .cloned()
                        .collect();

                    if filtered.is_empty() {
                        ui.vertical_centered(|ui| {
                            ui.add_space((mid_h * 0.28).max(16.0));
                            ui.label(
                                egui::RichText::new("Project Media is empty")
                                    .size(13.0)
                                    .color(Color32::from_rgb(150, 150, 150)),
                            );
                            ui.add_space(4.0);
                            ui.label(
                                egui::RichText::new(
                                    "Drag & drop 240fps gameplay (.mp4/.mkv) or music (.mp3/.wav) anywhere into Regas",
                                )
                                .size(11.0)
                                .color(Color32::from_rgb(115, 115, 115)),
                            );
                        });
                        return;
                    }

                    let mut to_add: Option<u64> = None;
                    let mut to_remove: Option<u64> = None;
                    let avail_w = (grid_w - 26.0).max(145.0);
                    let card_w = 140.0_f32;
                    let thumb_h = 79.0_f32;
                    let label_h = 20.0_f32;
                    let gap = 8.0_f32;
                    let cols = ((avail_w + gap) / (card_w + gap)).floor().max(1.0) as usize;

                    egui::ScrollArea::vertical()
                        .id_salt("media_thumb_grid")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
                            for row in filtered.chunks(cols) {
                                ui.horizontal(|ui| {
                                    for a in row {
                                        let sel = self.selected_asset_id == Some(a.id);
                                        let (card_rect, resp) = ui.allocate_exact_size(
                                            Vec2::new(card_w, thumb_h + label_h),
                                            egui::Sense::click_and_drag(),
                                        );
                                        let p = ui.painter();

                                        // Card background
                                        let card_bg = if sel {
                                            Color32::from_rgb(36, 56, 78)
                                        } else if resp.hovered() {
                                            Color32::from_rgb(42, 42, 42)
                                        } else {
                                            Color32::from_rgb(32, 32, 32)
                                        };
                                        p.rect_filled(card_rect, 2.0, card_bg);

                                        let thumb_rect = Rect::from_min_size(
                                            card_rect.min + Vec2::new(1.0, 1.0),
                                            Vec2::new(card_w - 2.0, thumb_h - 1.0),
                                        );
                                        p.rect_filled(thumb_rect, 1.0, Color32::from_rgb(14, 14, 14));

                                        if a.kind == MediaKind::Audio {
                                            // Audio-only dusty-rose waveform card
                                            p.rect_filled(
                                                thumb_rect,
                                                1.0,
                                                Color32::from_rgb(48, 32, 38),
                                            );
                                            let mid_y = thumb_rect.center().y;
                                            let max_amp = thumb_rect.height() * 0.36;
                                            let bars = 28;
                                            let step_x = (thumb_rect.width() - 16.0) / bars as f32;
                                            let peaks_opt = self
                                                .audio
                                                .cache
                                                .lock()
                                                .unwrap()
                                                .get(&a.id)
                                                .map(|d| Arc::clone(&d.peaks));
                                            for i in 0..bars {
                                                let bx = thumb_rect.left() + 8.0 + i as f32 * step_x;
                                                let amp = if let Some(ref pk) = peaks_opt {
                                                    if !pk.is_empty() {
                                                        let idx = (i * pk.len()) / bars;
                                                        pk[idx.min(pk.len() - 1)].clamp(0.1, 1.0)
                                                    } else {
                                                        0.35
                                                    }
                                                } else {
                                                    let t = i as f32 * 0.55;
                                                    (0.25 + 0.55 * (t.sin().abs() * (t * 0.37).cos().abs()))
                                                        .clamp(0.15, 0.9)
                                                };
                                                let bh = (amp * max_amp).max(2.0);
                                                p.line_segment(
                                                    [Pos2::new(bx, mid_y - bh), Pos2::new(bx, mid_y + bh)],
                                                    Stroke::new(2.0_f32, AUDIO_WAVE),
                                                );
                                            }
                                        } else if let Some(tex) =
                                            self.filmstrip_tex.get(&a.id).and_then(|v| v.first())
                                        {
                                            p.image(
                                                tex.id(),
                                                thumb_rect,
                                                Rect::from_min_max(
                                                    Pos2::new(0.0, 0.0),
                                                    Pos2::new(1.0, 1.0),
                                                ),
                                                Color32::WHITE,
                                            );
                                        } else {
                                            p.text(
                                                thumb_rect.center(),
                                                egui::Align2::CENTER_CENTER,
                                                "Loading...",
                                                egui::FontId::proportional(10.0),
                                                Color32::from_rgb(115, 115, 115),
                                            );
                                        }

                                        // High-FPS GPU proxy / fps badge top-right
                                        if a.has_video && a.fps > 65.0 {
                                            let has_proxy = self.frame_cache.has_proxy(a.id);
                                            let (badge_txt, bg_c, fg_c) = if has_proxy {
                                                (
                                                    "GPU Proxy".to_string(),
                                                    Color32::from_rgba_unmultiplied(24, 112, 58, 225),
                                                    Color32::from_rgb(160, 255, 195),
                                                )
                                            } else {
                                                (
                                                    format!("{:.0}fps", a.fps),
                                                    Color32::from_rgba_unmultiplied(138, 88, 16, 225),
                                                    Color32::from_rgb(255, 222, 130),
                                                )
                                            };
                                            let bw = badge_txt.len() as f32 * 5.6 + 8.0;
                                            let brect = Rect::from_min_size(
                                                Pos2::new(
                                                    thumb_rect.right() - bw - 3.0,
                                                    thumb_rect.top() + 3.0,
                                                ),
                                                Vec2::new(bw, 14.0),
                                            );
                                            p.rect_filled(brect, 2.0, bg_c);
                                            p.text(
                                                brect.center(),
                                                egui::Align2::CENTER_CENTER,
                                                badge_txt,
                                                egui::FontId::proportional(9.0),
                                                fg_c,
                                            );
                                        }

                                        // Duration pill bottom-left of thumbnail
                                        let dur_str = format_short_dur(a.duration_sec);
                                        let dw = dur_str.len() as f32 * 5.4 + 8.0;
                                        let drect = Rect::from_min_size(
                                            Pos2::new(
                                                thumb_rect.left() + 3.0,
                                                thumb_rect.bottom() - 16.0,
                                            ),
                                            Vec2::new(dw, 13.0),
                                        );
                                        p.rect_filled(
                                            drect,
                                            1.5,
                                            Color32::from_rgba_unmultiplied(0, 0, 0, 185),
                                        );
                                        p.text(
                                            drect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            dur_str,
                                            egui::FontId::monospace(9.0),
                                            Color32::from_rgb(225, 225, 225),
                                        );

                                        // Filename cleanly underneath
                                        let name_rect = Rect::from_min_max(
                                            Pos2::new(card_rect.left() + 4.0, thumb_rect.bottom()),
                                            Pos2::new(card_rect.right() - 4.0, card_rect.bottom()),
                                        );
                                        let short_name = truncate_label(&a.name, 20);
                                        p.text(
                                            Pos2::new(name_rect.left(), name_rect.center().y),
                                            egui::Align2::LEFT_CENTER,
                                            short_name,
                                            egui::FontId::proportional(10.5),
                                            if sel {
                                                Color32::WHITE
                                            } else {
                                                Color32::from_rgb(214, 214, 214)
                                            },
                                        );

                                        // Selection / hover border
                                        let stroke = if sel {
                                            Stroke::new(1.8_f32, VEGAS_BLUE_BRIGHT)
                                        } else if resp.hovered() {
                                            Stroke::new(1.0_f32, Color32::from_rgb(95, 95, 95))
                                        } else {
                                            Stroke::new(1.0_f32, Color32::from_rgb(48, 48, 48))
                                        };
                                        p.rect_stroke(card_rect, 2.0, stroke, egui::StrokeKind::Inside);

                                        if resp.clicked() {
                                            self.selected_asset_id = Some(a.id);
                                        }
                                        if resp.double_clicked() {
                                            self.selected_asset_id = Some(a.id);
                                            to_add = Some(a.id);
                                        }
                                        if resp.drag_started() {
                                            self.selected_asset_id = Some(a.id);
                                            self.dragging_asset_id = Some(a.id);
                                        }
                                        if resp.secondary_clicked() {
                                            self.selected_asset_id = Some(a.id);
                                        }
                                        let aid_ctx = a.id;
                                        resp.context_menu(|ui| {
                                            if ui.button("Add to Timeline at Playhead").clicked() {
                                                to_add = Some(aid_ctx);
                                                ui.close_menu();
                                            }
                                            ui.separator();
                                            if ui.button("Remove from Project").clicked() {
                                                to_remove = Some(aid_ctx);
                                                ui.close_menu();
                                            }
                                        });
                                        resp.on_hover_text(format!(
                                            "{}\nDrag onto any timeline track or double-click to add\nRight-click for options",
                                            a.name
                                        ));
                                    }
                                });
                            }
                        });

                    if let Some(aid) = to_add {
                        self.add_asset_to_timeline(aid, self.playhead_sec);
                    }
                    if let Some(aid) = to_remove {
                        self.remove_asset_by_id(aid);
                    }
                });
        });

        // Bottom VEGAS 22 Media Metadata Info Strip
        egui::Frame::NONE
            .fill(Color32::from_rgb(26, 26, 26))
            .stroke(Stroke::new(1.0_f32, BORDER_COL))
            .inner_margin(egui::Margin::symmetric(8, 3))
            .show(ui, |ui| {
                ui.set_min_size(Vec2::new(full_w - 16.0, meta_h - 6.0));
                ui.set_max_size(Vec2::new(full_w - 16.0, meta_h - 6.0));
                let sel_asset = self
                    .selected_asset_id
                    .and_then(|id| self.project.find_asset(id))
                    .or_else(|| self.project.assets.first());

                if let Some(a) = sel_asset {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        let vid_line = if a.has_video {
                            let tc = format_timecode(a.duration_sec, a.fps.max(1.0));
                            let codec = if a.video_codec.is_empty() {
                                "Video"
                            } else {
                                a.video_codec.as_str()
                            };
                            format!(
                                "Video: {}x{}x32; {:.3} fps; {}; {}",
                                a.width, a.height, a.fps, tc, codec
                            )
                        } else {
                            "Video: None".to_string()
                        };
                        let aud_line = if a.has_audio {
                            let info = if a.audio_info.is_empty() {
                                "48000 Hz, 16 Bits, Stereo"
                            } else {
                                a.audio_info.as_str()
                            };
                            format!("Audio: {info}")
                        } else {
                            "Audio: None".to_string()
                        };
                        ui.label(
                            egui::RichText::new(vid_line)
                                .size(10.5)
                                .color(Color32::from_rgb(196, 196, 196)),
                        );
                        ui.label(
                            egui::RichText::new(aud_line)
                                .size(10.5)
                                .color(Color32::from_rgb(162, 162, 162)),
                        );
                    });
                } else {
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            egui::RichText::new(
                                "Select a media file to inspect Video & Audio stream metadata",
                            )
                            .size(10.5)
                            .color(Color32::from_rgb(128, 128, 128)),
                        );
                    });
                }
            });
    }

    fn ui_tab_video_fx(&mut self, ui: &mut egui::Ui, body_h: f32) {
        let full_w = ui.available_width();
        let list_w = 166.0_f32;
        let ctrl_w = (full_w - list_w).max(150.0);

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;

            // Left plug-in browser with search, category tabs & favorite stars
            egui::Frame::NONE
                .fill(Color32::from_rgb(28, 28, 28))
                .stroke(Stroke::new(1.0_f32, BORDER_COL))
                .inner_margin(egui::Margin::symmetric(5, 6))
                .show(ui, |ui| {
                    ui.set_min_size(Vec2::new(list_w - 10.0, body_h - 12.0));
                    ui.set_max_size(Vec2::new(list_w - 10.0, body_h - 12.0));
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.label(
                            egui::RichText::new("Video FX Plug-Ins")
                                .size(10.5)
                                .strong()
                                .color(Color32::from_rgb(155, 155, 155)),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut self.fx_search)
                                .desired_width(list_w - 14.0)
                                .hint_text("Search plug-ins...")
                                .font(egui::TextStyle::Small),
                        );

                        // Category filter pills
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(2.0, 2.0);
                            for cat in [
                                FxCategory::All,
                                FxCategory::Blend,
                                FxCategory::Color,
                                FxCategory::Blur,
                                FxCategory::Creative,
                                FxCategory::Favorites,
                            ] {
                                let active = self.fx_category == cat;
                                let btn = egui::Button::new(
                                    egui::RichText::new(cat.label()).size(9.5).color(if active {
                                        Color32::WHITE
                                    } else {
                                        Color32::from_rgb(176, 176, 176)
                                    }),
                                )
                                .min_size(Vec2::new(28.0, 16.0))
                                .fill(if active {
                                    VEGAS_BLUE
                                } else {
                                    Color32::from_rgb(40, 40, 40)
                                });
                                if ui.add(btn).clicked() {
                                    self.fx_category = cat;
                                }
                            }
                        });
                        ui.add_space(2.0);

                        let all_plugs = [
                            VideoFxPlugin::FrameBlending,
                            VideoFxPlugin::ColorGrading,
                            VideoFxPlugin::VegasGlow,
                            VideoFxPlugin::BlurSharpen,
                            VideoFxPlugin::CreativeGlitch,
                            VideoFxPlugin::PanCrop,
                            VideoFxPlugin::Presets,
                        ];

                        let mut shown = 0usize;
                        for plug in all_plugs {
                            if !plug.matches_category(self.fx_category, &self.fx_favorites)
                                || !plug.matches_search(&self.fx_search)
                            {
                                continue;
                            }
                            shown += 1;
                            let active = self.fx_plugin == plug;
                            let is_fav = self.fx_favorites.contains(&plug);
                            let (clicked_row, toggled_fav) =
                                sidebar_fx_row(ui, plug.label(), active, is_fav);
                            if clicked_row {
                                self.fx_plugin = plug;
                            }
                            if toggled_fav {
                                if is_fav {
                                    self.fx_favorites.remove(&plug);
                                } else {
                                    self.fx_favorites.insert(plug);
                                }
                            }
                        }
                        if shown == 0 {
                            ui.add_space(8.0);
                            ui.label(
                                egui::RichText::new("No matching plug-ins")
                                    .size(10.0)
                                    .color(Color32::from_rgb(120, 120, 120)),
                            );
                        }
                    });
                });

            // Right plug-in controls
            egui::Frame::NONE
                .fill(BG_MATTE)
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_min_size(Vec2::new(ctrl_w - 16.0, body_h - 16.0));
                    ui.set_max_size(Vec2::new(ctrl_w - 16.0, body_h - 16.0));

                    egui::ScrollArea::vertical()
                        .id_salt("video_fx_controls")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 6.0;
                            let Some(sel_id) = self.selected_clip_id else {
                                ui.add_space(24.0);
                                ui.vertical_centered(|ui| {
                                    ui.label(
                                        egui::RichText::new("No timeline event selected")
                                            .size(12.5)
                                            .color(Color32::from_rgb(160, 160, 160)),
                                    );
                                    ui.label(
                                        egui::RichText::new(
                                            "Click any video clip (or its fx pill) on the timeline to edit Frame Blending & FX.",
                                        )
                                        .size(11.0)
                                        .color(Color32::from_rgb(120, 120, 120)),
                                    );
                                });
                                return;
                            };

                            let mut status_out: Option<String> = None;
                            let mut did_preset = false;

                            if let Some((_, clip)) = self.project.find_clip_mut(sel_id) {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(format!("Event: {}", clip.name))
                                            .strong()
                                            .size(11.5)
                                            .color(Color32::from_rgb(120, 198, 255)),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.checkbox(&mut clip.fx.enabled, "FX Enabled");
                                        },
                                    );
                                });
                                ui.separator();

                                match self.fx_plugin {
                                    VideoFxPlugin::FrameBlending => {
                                        vegas_box(
                                            ui,
                                            "240fps -> 60fps YouTube Smoothness Presets",
                                            |ui| {
                                                ui.horizontal_wrapped(|ui| {
                                                    for (key, lbl, tip) in [
                                                        (
                                                            "interp_butter_240",
                                                            "OpenSVP GPU Interp (480->60)",
                                                            "Built-in OpenSVP OpenCL GPU 2x optical interpolation + fused on-GPU 8-frame Gaussian blend + HUD mask",
                                                        ),
                                                        (
                                                            "interp_turbo_240",
                                                            "OpenSVP Turbo (3x Faster)",
                                                            "Built-in OpenSVP OpenCL GPU Turbo optical flow (3x+ faster) + fused on-GPU 6-frame Gaussian blend + HUD mask",
                                                        ),
                                                        (
                                                            "butter_240_60",
                                                            "Butter Smooth (6f Gaussian)",
                                                            "Silky 240->60fps Gaussian weighted 6-frame motion blur",
                                                        ),
                                                        (
                                                            "shutter_360_240",
                                                            "Crisp 360° Shutter (4f Equal)",
                                                            "Clean 4-frame 360° shutter blend for crisp 240->60fps",
                                                        ),
                                                        (
                                                            "ultra_silky_240",
                                                            "Ultra Silky (8f Gaussian)",
                                                            "Heavy dreamy 8-frame Gaussian blend for cinematic 60fps",
                                                        ),
                                                    ] {
                                                        let btn = egui::Button::new(
                                                            egui::RichText::new(lbl)
                                                                .size(11.0)
                                                                .color(Color32::WHITE),
                                                        )
                                                        .fill(VEGAS_BLUE);
                                                        if ui.add(btn).on_hover_text(tip).clicked() {
                                                            apply_clip_preset(clip, key);
                                                            status_out = Some(format!(
                                                                "Applied Frame Blend preset: {lbl}"
                                                            ));
                                                            did_preset = true;
                                                        }
                                                    }
                                                });
                                            },
                                        );

                                        vegas_box(ui, "Resample & Motion Blur Parameters", |ui| {
                                            ui.horizontal(|ui| {
                                                ui.label("Resample Mode:");
                                                egui::ComboBox::from_id_salt("resample_mode")
                                                    .selected_text(clip.resample.label())
                                                    .width(210.0)
                                                    .show_ui(ui, |ui| {
                                                        for mode in [
                                                            ResampleMode::WeightedBlend,
                                                            ResampleMode::InterpolateBlend,
                                                            ResampleMode::OpticalFlow,
                                                            ResampleMode::SmartResample,
                                                            ResampleMode::ForceResample,
                                                            ResampleMode::DisableResample,
                                                        ] {
                                                            ui.selectable_value(
                                                                &mut clip.resample,
                                                                mode,
                                                                mode.label(),
                                                            );
                                                        }
                                                    });
                                            });

                                            if matches!(
                                                clip.resample,
                                                ResampleMode::InterpolateBlend
                                                    | ResampleMode::OpticalFlow
                                            ) {
                                                egui::Frame::NONE
                                                    .fill(Color32::from_rgb(24, 92, 48))
                                                    .corner_radius(2.0)
                                                    .inner_margin(egui::Margin::symmetric(6, 2))
                                                    .show(ui, |ui| {
                                                        ui.label(
                                                            egui::RichText::new(
                                                                "Built-In OpenSVP GPU Engine (OpenCL + On-GPU Blend)",
                                                            )
                                                            .size(10.0)
                                                            .strong()
                                                            .color(Color32::from_rgb(148, 252, 186)),
                                                        );
                                                    });

                                                ui.horizontal_wrapped(|ui| {
                                                    ui.label("GPU Speed Mode:");
                                                    for (spd, lbl) in [
                                                        (0u8, "Quality"),
                                                        (1u8, "Fast (2x)"),
                                                        (2u8, "Turbo (3x+)"),
                                                        (3u8, "Ludicrous"),
                                                    ] {
                                                        let active = clip.svp_speed == spd;
                                                        let btn = egui::Button::new(
                                                            egui::RichText::new(lbl)
                                                                .size(10.5)
                                                                .color(if active {
                                                                    Color32::WHITE
                                                                } else {
                                                                    Color32::from_rgb(205, 205, 205)
                                                                }),
                                                        )
                                                        .fill(if active {
                                                            VEGAS_BLUE
                                                        } else {
                                                            Color32::from_rgb(48, 48, 48)
                                                        });
                                                        if ui.add(btn).clicked() {
                                                            clip.svp_speed = spd;
                                                        }
                                                    }
                                                });

                                                ui.checkbox(
                                                    &mut clip.hud_protect,
                                                    "Protect Static HUD / GUI (Anti-Warp Mask)",
                                                );

                                                ui.horizontal_wrapped(|ui| {
                                                    ui.label("Interpolation Multiplier:");
                                                    for (mult, lbl) in [
                                                        (2, "2x (480fps)"),
                                                        (3, "3x (720fps)"),
                                                        (4, "4x (960fps)"),
                                                    ] {
                                                        let active = clip.interp_mult == mult;
                                                        let btn = egui::Button::new(
                                                            egui::RichText::new(lbl)
                                                                .size(10.5)
                                                                .color(if active {
                                                                    Color32::WHITE
                                                                } else {
                                                                    Color32::from_rgb(205, 205, 205)
                                                                }),
                                                        )
                                                        .fill(if active {
                                                            VEGAS_BLUE
                                                        } else {
                                                            Color32::from_rgb(48, 48, 48)
                                                        });
                                                        if ui.add(btn).clicked() {
                                                            clip.interp_mult = mult;
                                                        }
                                                    }
                                                });
                                            }

                                            if matches!(
                                                clip.resample,
                                                ResampleMode::WeightedBlend
                                                    | ResampleMode::InterpolateBlend
                                                    | ResampleMode::ForceResample
                                                    | ResampleMode::SmartResample
                                            ) {
                                                ui.horizontal(|ui| {
                                                    ui.label("Weight Curve:");
                                                    egui::ComboBox::from_id_salt("blend_curve")
                                                        .selected_text(clip.blend_curve.label())
                                                        .width(185.0)
                                                        .show_ui(ui, |ui| {
                                                            for curve in [
                                                                BlendWeightCurve::Gaussian,
                                                                BlendWeightCurve::Equal,
                                                                BlendWeightCurve::Pyramid,
                                                                BlendWeightCurve::Ascending,
                                                                BlendWeightCurve::Descending,
                                                            ] {
                                                                ui.selectable_value(
                                                                    &mut clip.blend_curve,
                                                                    curve,
                                                                    curve.label(),
                                                                );
                                                            }
                                                        });
                                                });
                                                ui.add(
                                                    egui::Slider::new(&mut clip.blend_frames, 2..=16)
                                                        .text("Blend Frames"),
                                                );
                                                ui.add(
                                                    egui::Slider::new(
                                                        &mut clip.blend_intensity,
                                                        0.3..=2.0,
                                                    )
                                                    .text("Blend Intensity"),
                                                );
                                            }

                                            ui.separator();
                                            ui.horizontal(|ui| {
                                                let old_speed = clip.speed;
                                                if ui
                                                    .add(
                                                        egui::Slider::new(
                                                            &mut clip.speed,
                                                            0.15..=4.0,
                                                        )
                                                        .text("Velocity"),
                                                    )
                                                    .changed()
                                                {
                                                    clip.duration_sec = (clip.duration_sec
                                                        * (old_speed / clip.speed))
                                                        .max(0.15);
                                                }
                                                for &(lbl, sp) in
                                                    &[("0.5x", 0.5), ("1x", 1.0), ("2x", 2.0)]
                                                {
                                                    if ui.small_button(lbl).clicked() {
                                                        let o = clip.speed;
                                                        clip.speed = sp;
                                                        clip.duration_sec = (clip.duration_sec
                                                            * (o / sp))
                                                            .max(0.15);
                                                    }
                                                }
                                            });
                                        });
                                    }
                                    VideoFxPlugin::ColorGrading => {
                                        vegas_box(ui, "VEGAS Color Curves, Balance & Levels", |ui| {
                                            ui.add(
                                                egui::Slider::new(
                                                    &mut clip.fx.brightness,
                                                    -0.4..=0.4,
                                                )
                                                .text("Brightness"),
                                            );
                                            ui.add(
                                                egui::Slider::new(&mut clip.fx.contrast, 0.5..=1.8)
                                                    .text("Contrast"),
                                            );
                                            ui.add(
                                                egui::Slider::new(
                                                    &mut clip.fx.saturation,
                                                    0.0..=2.2,
                                                )
                                                .text("Saturation"),
                                            );
                                            ui.add(
                                                egui::Slider::new(&mut clip.fx.gamma, 0.5..=1.8)
                                                    .text("Gamma"),
                                            );
                                            ui.separator();
                                            ui.add(
                                                egui::Slider::new(
                                                    &mut clip.fx.hue_shift,
                                                    -180.0..=180.0,
                                                )
                                                .suffix("°")
                                                .text("Hue Shift"),
                                            );
                                            ui.add(
                                                egui::Slider::new(
                                                    &mut clip.fx.temperature,
                                                    -1.0..=1.0,
                                                )
                                                .text("Temperature (Cool / Warm)"),
                                            );
                                            ui.add(
                                                egui::Slider::new(
                                                    &mut clip.fx.grayscale,
                                                    0.0..=1.0,
                                                )
                                                .text("Grayscale / B&W Mix"),
                                            );
                                            ui.checkbox(&mut clip.fx.invert, "Invert Colors");
                                            if ui.small_button("Reset Color Grading").clicked() {
                                                clip.fx.brightness = 0.0;
                                                clip.fx.contrast = 1.0;
                                                clip.fx.saturation = 1.0;
                                                clip.fx.gamma = 1.0;
                                                clip.fx.hue_shift = 0.0;
                                                clip.fx.temperature = 0.0;
                                                clip.fx.grayscale = 0.0;
                                                clip.fx.invert = false;
                                            }
                                        });
                                    }
                                    VideoFxPlugin::VegasGlow => {
                                        vegas_box(ui, "VEGAS Glow / Bloom", |ui| {
                                            ui.checkbox(
                                                &mut clip.fx.glow_enabled,
                                                "Enable VEGAS Glow",
                                            );
                                            ui.add_enabled(
                                                clip.fx.glow_enabled,
                                                egui::Slider::new(
                                                    &mut clip.fx.glow_threshold,
                                                    0.1..=0.95,
                                                )
                                                .text("Threshold"),
                                            );
                                            ui.add_enabled(
                                                clip.fx.glow_enabled,
                                                egui::Slider::new(
                                                    &mut clip.fx.glow_intensity,
                                                    0.0..=1.5,
                                                )
                                                .text("Intensity"),
                                            );
                                            ui.add_enabled(
                                                clip.fx.glow_enabled,
                                                egui::Slider::new(
                                                    &mut clip.fx.glow_radius,
                                                    2.0..=28.0,
                                                )
                                                .text("Radius"),
                                            );
                                        });
                                    }
                                    VideoFxPlugin::BlurSharpen => {
                                        vegas_box(
                                            ui,
                                            "Gaussian Blur, Unsharp Mask & Pixelate",
                                            |ui| {
                                                ui.add(
                                                    egui::Slider::new(
                                                        &mut clip.fx.sharpen,
                                                        0.0..=2.0,
                                                    )
                                                    .text("Sharpen"),
                                                );
                                                ui.add(
                                                    egui::Slider::new(
                                                        &mut clip.fx.blur_radius,
                                                        0.0..=18.0,
                                                    )
                                                    .text("Gaussian Blur"),
                                                );
                                                ui.add(
                                                    egui::Slider::new(
                                                        &mut clip.fx.pixelate,
                                                        0.0..=1.0,
                                                    )
                                                    .text("Pixelate / Mosaic"),
                                                );
                                            },
                                        );
                                    }
                                    VideoFxPlugin::CreativeGlitch => {
                                        vegas_box(
                                            ui,
                                            "Creative, RGB Glitch, Mirror & Beat FX",
                                            |ui| {
                                                ui.add(
                                                    egui::Slider::new(
                                                        &mut clip.fx.chroma_aberration,
                                                        0.0..=1.0,
                                                    )
                                                    .text("Chromatic Aberration / RGB Split"),
                                                );
                                                ui.horizontal(|ui| {
                                                    ui.checkbox(
                                                        &mut clip.fx.mirror_x,
                                                        "Mirror Horizontal",
                                                    );
                                                    ui.checkbox(
                                                        &mut clip.fx.mirror_y,
                                                        "Mirror Vertical",
                                                    );
                                                });
                                                ui.separator();
                                                ui.add(
                                                    egui::Slider::new(
                                                        &mut clip.fx.vignette,
                                                        0.0..=1.0,
                                                    )
                                                    .text("Vignette"),
                                                );
                                                ui.add(
                                                    egui::Slider::new(
                                                        &mut clip.fx.flash_in_sec,
                                                        0.0..=0.45,
                                                    )
                                                    .text("Beat Flash In (s)"),
                                                );
                                                ui.add(
                                                    egui::Slider::new(
                                                        &mut clip.fx.shake_intensity,
                                                        0.0..=1.0,
                                                    )
                                                    .text("Beat Shake"),
                                                );
                                                ui.add_enabled(
                                                    clip.fx.shake_intensity > 0.01,
                                                    egui::Slider::new(
                                                        &mut clip.fx.shake_freq,
                                                        6.0..=35.0,
                                                    )
                                                    .text("Shake Freq"),
                                                );
                                            },
                                        );
                                    }
                                    VideoFxPlugin::PanCrop => {
                                        vegas_box(ui, "Event Pan / Crop & Keyframe Animation", |ui| {
                                            ui.add(
                                                egui::Slider::new(&mut clip.opacity, 0.0..=1.0)
                                                    .text("Opacity"),
                                            );
                                            ui.add(
                                                egui::Slider::new(
                                                    &mut clip.pan_crop.zoom,
                                                    1.0..=3.0,
                                                )
                                                .text("Start Zoom"),
                                            );
                                            ui.add(
                                                egui::Slider::new(
                                                    &mut clip.pan_crop.pan_x,
                                                    -0.45..=0.45,
                                                )
                                                .text("Start Pan X"),
                                            );
                                            ui.add(
                                                egui::Slider::new(
                                                    &mut clip.pan_crop.pan_y,
                                                    -0.45..=0.45,
                                                )
                                                .text("Start Pan Y"),
                                            );
                                            ui.add(
                                                egui::Slider::new(
                                                    &mut clip.pan_crop.rotation_deg,
                                                    -35.0..=35.0,
                                                )
                                                .text("Start Angle °"),
                                            );
                                            ui.add(
                                                egui::Slider::new(
                                                    &mut clip.gain_db,
                                                    -24.0..=12.0,
                                                )
                                                .text("Event Gain (dB)"),
                                            );
                                            ui.separator();
                                            ui.checkbox(
                                                &mut clip.pan_crop.animate,
                                                "Enable Start -> End Keyframe Animation",
                                            );
                                            ui.add_enabled(
                                                clip.pan_crop.animate,
                                                egui::Slider::new(
                                                    &mut clip.pan_crop.end_zoom,
                                                    1.0..=3.0,
                                                )
                                                .text("End Zoom"),
                                            );
                                            ui.add_enabled(
                                                clip.pan_crop.animate,
                                                egui::Slider::new(
                                                    &mut clip.pan_crop.end_pan_x,
                                                    -0.45..=0.45,
                                                )
                                                .text("End Pan X"),
                                            );
                                            ui.add_enabled(
                                                clip.pan_crop.animate,
                                                egui::Slider::new(
                                                    &mut clip.pan_crop.end_pan_y,
                                                    -0.45..=0.45,
                                                )
                                                .text("End Pan Y"),
                                            );
                                            ui.add_enabled(
                                                clip.pan_crop.animate,
                                                egui::Slider::new(
                                                    &mut clip.pan_crop.end_rotation_deg,
                                                    -35.0..=35.0,
                                                )
                                                .text("End Angle °"),
                                            );
                                            ui.add_enabled_ui(clip.pan_crop.animate, |ui| {
                                                ui.horizontal(|ui| {
                                                    ui.label("Easing Curve:");
                                                    egui::ComboBox::from_id_salt("pancrop_ease")
                                                        .selected_text(clip.pan_crop.ease.label())
                                                        .width(160.0)
                                                        .show_ui(ui, |ui| {
                                                            for ease in [
                                                                KeyframeEase::Linear,
                                                                KeyframeEase::EaseIn,
                                                                KeyframeEase::EaseOut,
                                                                KeyframeEase::EaseInOut,
                                                            ] {
                                                                ui.selectable_value(
                                                                    &mut clip.pan_crop.ease,
                                                                    ease,
                                                                    ease.label(),
                                                                );
                                                            }
                                                        });
                                                });
                                            });
                                            if ui.small_button("Reset Pan / Crop").clicked() {
                                                clip.pan_crop = Default::default();
                                            }
                                        });
                                    }
                                    VideoFxPlugin::Presets => {
                                        let presets = [
                                            (
                                                "interp_butter_240",
                                                "OpenSVP GPU Interp + Blend (240->480->60)",
                                                "Built-in OpenCL GPU 2x optical interpolation (Fast 1) + fused on-GPU 8-frame Gaussian blend + HUD mask",
                                            ),
                                            (
                                                "interp_turbo_240",
                                                "OpenSVP GPU Turbo (240->480->60, 3x+ Faster)",
                                                "Built-in OpenCL GPU optical flow (Fast 2) + fused on-GPU Gaussian blend + HUD mask",
                                            ),
                                            (
                                                "butter_240_60",
                                                "Butter Smooth 240->60fps (6f Gaussian)",
                                                "Silky 240->60fps Gaussian weighted 6-frame motion blur",
                                            ),
                                            (
                                                "shutter_360_240",
                                                "Crisp 360° Shutter 240->60fps (4f Equal)",
                                                "Clean 4-frame 360° shutter blend for crisp 240->60fps",
                                            ),
                                            (
                                                "ultra_silky_240",
                                                "Ultra Silky 240->60fps (8f Gaussian)",
                                                "Heavy dreamy 8-frame Gaussian blend for cinematic 60fps",
                                            ),
                                            (
                                                "smoothie_60",
                                                "Smoothie 60fps Frame Blend (6f)",
                                                "Turns high-FPS footage into smooth 60fps",
                                            ),
                                            (
                                                "vegas_smart",
                                                "VEGAS Classic Smart Resample",
                                                "Standard VEGAS Pro Smart Resample frame blending",
                                            ),
                                            (
                                                "vibrant_cc",
                                                "Clean Vibrant Gameplay CC",
                                                "Crisp contrast, boosted saturation, subtle sharpen",
                                            ),
                                            (
                                                "hypixel_glow",
                                                "Showcase Glow & Vignette",
                                                "Soft VEGAS highlight bloom + subtle dark vignette",
                                            ),
                                            (
                                                "beat_impact",
                                                "Beat Drop Impact (Flash + Shake)",
                                                "White flash fade-in + damped impact camera shake",
                                            ),
                                            (
                                                "rgb_beat_drop",
                                                "RGB Beat Drop (Chroma + Flash + Shake)",
                                                "Chromatic aberration RGB split + impact flash + camera shake",
                                            ),
                                            (
                                                "cinematic_zoom",
                                                "Cinematic Slow Zoom (Animated Pan/Crop)",
                                                "Smooth EaseInOut animated 1.0x -> 1.14x keyframe push-in",
                                            ),
                                            (
                                                "noir_bw",
                                                "Film Noir B&W (High-Contrast Grayscale)",
                                                "Full monochrome B&W grade with punchy contrast and vignette",
                                            ),
                                            (
                                                "slowmo_half",
                                                "Smooth 0.5x Slow-Mo (Optical Flow)",
                                                "Half-speed velocity with motion-compensated optical flow",
                                            ),
                                            (
                                                "reset_fx",
                                                "Reset Clip FX & Pan/Crop",
                                                "Clears all color/glow/pan-crop FX on selected clip",
                                            ),
                                        ];
                                        for (key, title, desc) in presets {
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        egui::RichText::new(title).size(11.0),
                                                    )
                                                    .min_size(Vec2::new(
                                                        ui.available_width(),
                                                        24.0,
                                                    )),
                                                )
                                                .on_hover_text(desc)
                                                .clicked()
                                            {
                                                apply_clip_preset(clip, key);
                                                status_out = Some(format!("Applied preset: {title}"));
                                                did_preset = true;
                                            }
                                        }
                                    }
                                }
                            }

                            if did_preset {
                                self.push_undo();
                            }
                            if let Some(msg) = status_out {
                                self.set_status(msg, false);
                            }
                        });
                });
        });
    }

    fn ui_tab_transitions(&mut self, ui: &mut egui::Ui, body_h: f32) {
        let full_w = ui.available_width();
        let list_w = 152.0_f32;
        let right_w = (full_w - list_w).max(150.0);

        let all_transitions = [
            TransitionKind::Crossfade,
            TransitionKind::FadeBlack,
            TransitionKind::FlashWhite,
            TransitionKind::WipeLeft,
            TransitionKind::WipeRight,
            TransitionKind::ZoomSlide,
            TransitionKind::IrisCircle,
            TransitionKind::DiagonalWipe,
            TransitionKind::ZoomBlur,
        ];
        let q = self.trans_search.trim().to_ascii_lowercase();
        let filtered_transitions: Vec<TransitionKind> = all_transitions
            .iter()
            .copied()
            .filter(|tr| q.is_empty() || tr.label().to_ascii_lowercase().contains(&q))
            .collect();

        let cur_trans = self
            .selected_clip_id
            .and_then(|id| self.project.find_clip(id))
            .map(|(_, c)| c.transition);

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;

            // Left TransitionKind list with search box
            egui::Frame::NONE
                .fill(Color32::from_rgb(28, 28, 28))
                .stroke(Stroke::new(1.0_f32, BORDER_COL))
                .inner_margin(egui::Margin::symmetric(5, 6))
                .show(ui, |ui| {
                    ui.set_min_size(Vec2::new(list_w - 10.0, body_h - 12.0));
                    ui.set_max_size(Vec2::new(list_w - 10.0, body_h - 12.0));
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(
                            egui::RichText::new("Transitions")
                                .size(10.5)
                                .strong()
                                .color(Color32::from_rgb(155, 155, 155)),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut self.trans_search)
                                .desired_width(list_w - 14.0)
                                .hint_text("Search transitions...")
                                .font(egui::TextStyle::Small),
                        );
                        ui.add_space(2.0);
                        for &tr in &filtered_transitions {
                            let active = cur_trans == Some(tr);
                            if sidebar_row(ui, tr.label(), active).clicked() {
                                if let Some(sel_id) = self.selected_clip_id {
                                    if let Some((_, c)) = self.project.find_clip_mut(sel_id) {
                                        c.transition = tr;
                                    }
                                    self.push_undo();
                                }
                            }
                        }
                    });
                });

            // Right Visual A / B Graphic Tiles + Fade In / Out sliders
            egui::Frame::NONE
                .fill(BG_MATTE)
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_min_size(Vec2::new(right_w - 16.0, body_h - 16.0));
                    ui.set_max_size(Vec2::new(right_w - 16.0, body_h - 16.0));
                    egui::ScrollArea::vertical()
                        .id_salt("transitions_right")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new(
                                    "Overlap two clips on the same track for an automatic VEGAS crossfade, then pick a style:",
                                )
                                .size(11.0)
                                .color(Color32::from_rgb(156, 156, 156)),
                            );
                            ui.add_space(6.0);

                            // Visual A / B graphic tiles for all 9 transitions
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                                for &tr in &filtered_transitions {
                                    let active = cur_trans == Some(tr);
                                    let (rect, resp) = ui.allocate_exact_size(
                                        Vec2::new(104.0, 68.0),
                                        egui::Sense::click(),
                                    );
                                    let p = ui.painter();
                                    p.rect_filled(rect, 2.0, Color32::from_rgb(30, 30, 30));

                                    let graphic = Rect::from_min_max(
                                        rect.min + Vec2::new(4.0, 4.0),
                                        Pos2::new(rect.right() - 4.0, rect.bottom() - 18.0),
                                    );
                                    let mid_x = graphic.center().x;
                                    let left_half = Rect::from_min_max(
                                        graphic.min,
                                        Pos2::new(mid_x, graphic.bottom()),
                                    );
                                    let right_half = Rect::from_min_max(
                                        Pos2::new(mid_x, graphic.top()),
                                        graphic.max,
                                    );

                                    match tr {
                                        TransitionKind::Crossfade => {
                                            p.rect_filled(left_half, 0.0, Color32::from_rgb(56, 98, 148));
                                            p.rect_filled(right_half, 0.0, Color32::from_rgb(98, 72, 134));
                                            let blend_mid = Rect::from_center_size(
                                                graphic.center(),
                                                Vec2::new(26.0, graphic.height()),
                                            );
                                            p.rect_filled(
                                                blend_mid,
                                                0.0,
                                                Color32::from_rgba_unmultiplied(110, 145, 200, 140),
                                            );
                                        }
                                        TransitionKind::FadeBlack => {
                                            p.rect_filled(left_half, 0.0, Color32::from_rgb(52, 86, 124));
                                            p.rect_filled(right_half, 0.0, Color32::from_rgb(52, 86, 124));
                                            let mid = Rect::from_center_size(
                                                graphic.center(),
                                                Vec2::new(24.0, graphic.height()),
                                            );
                                            p.rect_filled(mid, 0.0, Color32::from_rgb(10, 10, 10));
                                        }
                                        TransitionKind::FlashWhite => {
                                            p.rect_filled(left_half, 0.0, Color32::from_rgb(58, 92, 132));
                                            p.rect_filled(right_half, 0.0, Color32::from_rgb(58, 92, 132));
                                            let mid = Rect::from_center_size(
                                                graphic.center(),
                                                Vec2::new(22.0, graphic.height()),
                                            );
                                            p.rect_filled(mid, 0.0, Color32::from_rgb(245, 245, 250));
                                        }
                                        TransitionKind::WipeLeft | TransitionKind::WipeRight => {
                                            p.rect_filled(left_half, 0.0, Color32::from_rgb(52, 104, 152));
                                            p.rect_filled(right_half, 0.0, Color32::from_rgb(138, 84, 104));
                                            p.line_segment(
                                                [Pos2::new(mid_x, graphic.top()), Pos2::new(mid_x, graphic.bottom())],
                                                Stroke::new(2.0_f32, Color32::WHITE),
                                            );
                                        }
                                        TransitionKind::ZoomSlide => {
                                            p.rect_filled(graphic, 0.0, Color32::from_rgb(48, 86, 124));
                                            p.rect_filled(
                                                graphic.shrink(8.0),
                                                1.0,
                                                Color32::from_rgb(122, 86, 148),
                                            );
                                        }
                                        TransitionKind::IrisCircle => {
                                            p.rect_filled(graphic, 0.0, Color32::from_rgb(50, 92, 140));
                                            let rad = graphic.height() * 0.38;
                                            p.circle_filled(
                                                graphic.center(),
                                                rad,
                                                Color32::from_rgb(138, 78, 124),
                                            );
                                            p.circle_stroke(
                                                graphic.center(),
                                                rad,
                                                Stroke::new(1.5_f32, Color32::WHITE),
                                            );
                                        }
                                        TransitionKind::DiagonalWipe => {
                                            p.rect_filled(graphic, 0.0, Color32::from_rgb(52, 98, 148));
                                            let tri = vec![
                                                graphic.right_top(),
                                                graphic.right_bottom(),
                                                graphic.left_bottom(),
                                            ];
                                            p.add(egui::Shape::convex_polygon(
                                                tri,
                                                Color32::from_rgb(132, 78, 108),
                                                Stroke::NONE,
                                            ));
                                            p.line_segment(
                                                [graphic.left_bottom(), graphic.right_top()],
                                                Stroke::new(1.8_f32, Color32::WHITE),
                                            );
                                        }
                                        TransitionKind::ZoomBlur => {
                                            p.rect_filled(graphic, 0.0, Color32::from_rgb(44, 74, 118));
                                            for (r_frac, alpha) in [(0.46, 70u8), (0.34, 115u8), (0.22, 175u8)] {
                                                p.circle_stroke(
                                                    graphic.center(),
                                                    graphic.height() * r_frac,
                                                    Stroke::new(
                                                        1.8_f32,
                                                        Color32::from_rgba_unmultiplied(150, 210, 255, alpha),
                                                    ),
                                                );
                                            }
                                            p.circle_filled(
                                                graphic.center(),
                                                graphic.height() * 0.16,
                                                Color32::from_rgb(112, 176, 240),
                                            );
                                        }
                                    }

                                    // A / B corner letters
                                    p.text(
                                        Pos2::new(graphic.left() + 8.0, graphic.center().y),
                                        egui::Align2::LEFT_CENTER,
                                        "A",
                                        egui::FontId::proportional(13.0),
                                        Color32::WHITE,
                                    );
                                    p.text(
                                        Pos2::new(graphic.right() - 8.0, graphic.center().y),
                                        egui::Align2::RIGHT_CENTER,
                                        "B",
                                        egui::FontId::proportional(13.0),
                                        Color32::WHITE,
                                    );

                                    p.text(
                                        Pos2::new(rect.center().x, rect.bottom() - 9.0),
                                        egui::Align2::CENTER_CENTER,
                                        truncate_label(tr.label(), 15),
                                        egui::FontId::proportional(9.5),
                                        Color32::from_rgb(215, 215, 215),
                                    );

                                    let stroke = if active {
                                        Stroke::new(1.8_f32, VEGAS_BLUE_BRIGHT)
                                    } else if resp.hovered() {
                                        Stroke::new(1.0_f32, Color32::from_rgb(100, 100, 100))
                                    } else {
                                        Stroke::new(1.0_f32, BORDER_COL)
                                    };
                                    p.rect_stroke(rect, 2.0, stroke, egui::StrokeKind::Inside);

                                    if resp.clicked() {
                                        if let Some(sel_id) = self.selected_clip_id {
                                            if let Some((_, c)) = self.project.find_clip_mut(sel_id) {
                                                c.transition = tr;
                                            }
                                            self.push_undo();
                                            self.set_status(
                                                format!("Set transition: {}", tr.label()),
                                                false,
                                            );
                                        }
                                    }
                                }
                            });

                            ui.add_space(8.0);
                            if let Some(sel_id) = self.selected_clip_id {
                                if let Some((_, clip)) = self.project.find_clip_mut(sel_id) {
                                    vegas_box(ui, "Event Fade In / Fade Out", |ui| {
                                        let max_f = (clip.duration_sec * 0.5).max(0.1);
                                        ui.add(
                                            egui::Slider::new(&mut clip.fade_in_sec, 0.0..=max_f)
                                                .text("Fade In (s)"),
                                        );
                                        ui.add(
                                            egui::Slider::new(&mut clip.fade_out_sec, 0.0..=max_f)
                                                .text("Fade Out (s)"),
                                        );
                                    });
                                }
                            } else {
                                ui.label(
                                    egui::RichText::new(
                                        "Select a clip on the timeline to adjust its transition or fade durations.",
                                    )
                                    .size(11.0)
                                    .color(Color32::from_rgb(130, 130, 130)),
                                );
                            }
                        });
                });
        });
    }

    fn ui_tab_generators(&mut self, ui: &mut egui::Ui, body_h: f32) {
        let full_w = ui.available_width();
        egui::Frame::NONE
            .fill(BG_MATTE)
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.set_min_size(Vec2::new(full_w - 16.0, body_h - 16.0));
                ui.set_max_size(Vec2::new(full_w - 16.0, body_h - 16.0));
                egui::ScrollArea::vertical()
                    .id_salt("media_gen_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 6.0;
                        vegas_box(ui, "VEGAS Titles & Solid Color Generators", |ui| {
                            ui.horizontal(|ui| {
                                ui.label("Title Text:");
                                ui.text_edit_singleline(&mut self.new_text_buf);
                            });
                            ui.horizontal_wrapped(|ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new("+ Gradient Title")
                                                .color(Color32::WHITE),
                                        )
                                        .fill(VEGAS_BLUE),
                                    )
                                    .clicked()
                                {
                                    let cid = self.project.alloc_id();
                                    let text = if self.new_text_buf.trim().is_empty() {
                                        "Title Overlay"
                                    } else {
                                        self.new_text_buf.trim()
                                    };
                                    let clip =
                                        ClipEvent::new_text(cid, text, self.playhead_sec, 3.0);
                                    if let Some(tr) = self
                                        .project
                                        .tracks
                                        .iter_mut()
                                        .find(|t| t.kind == TrackKind::Video)
                                    {
                                        tr.clips.push(clip);
                                        self.select_single_clip(cid);
                                        self.push_undo();
                                    }
                                }
                                if ui.button("+ Black Solid").clicked() {
                                    let cid = self.project.alloc_id();
                                    let clip = ClipEvent::new_solid(
                                        cid,
                                        "Black Solid",
                                        [0, 0, 0],
                                        self.playhead_sec,
                                        2.0,
                                    );
                                    if let Some(tr) = self
                                        .project
                                        .tracks
                                        .iter_mut()
                                        .find(|t| t.kind == TrackKind::Video)
                                    {
                                        tr.clips.push(clip);
                                        self.select_single_clip(cid);
                                        self.push_undo();
                                    }
                                }
                                if ui.button("+ White Flash").clicked() {
                                    let cid = self.project.alloc_id();
                                    let clip = ClipEvent::new_solid(
                                        cid,
                                        "White Flash",
                                        [255, 255, 255],
                                        self.playhead_sec,
                                        0.25,
                                    );
                                    if let Some(tr) = self
                                        .project
                                        .tracks
                                        .iter_mut()
                                        .find(|t| t.kind == TrackKind::Video)
                                    {
                                        tr.clips.push(clip);
                                        self.select_single_clip(cid);
                                        self.push_undo();
                                    }
                                }
                            });
                        });

                        if let Some(sel_id) = self.selected_clip_id {
                            if let Some((_, clip)) = self.project.find_clip_mut(sel_id) {
                                if let Some(ref mut tg) = clip.text_gen {
                                    vegas_box(ui, "Selected Text Event Properties", |ui| {
                                        ui.text_edit_singleline(&mut tg.text);
                                        ui.add(
                                            egui::Slider::new(&mut tg.font_size, 28.0..=320.0)
                                                .text("Font Size"),
                                        );
                                        ui.horizontal(|ui| {
                                            ui.label("Gradient:");
                                            ui.color_edit_button_srgb(&mut tg.color_start);
                                            ui.label("->");
                                            ui.color_edit_button_srgb(&mut tg.color_end);
                                        });
                                        ui.add(
                                            egui::Slider::new(&mut tg.pos_x, 0.05..=0.95)
                                                .text("Pos X"),
                                        );
                                        ui.add(
                                            egui::Slider::new(&mut tg.pos_y, 0.05..=0.95)
                                                .text("Pos Y"),
                                        );
                                        ui.checkbox(&mut tg.shadow, "Drop Shadow");
                                    });
                                }
                            }
                        }
                    });
            });
    }

    fn ui_tab_explorer(&mut self, ui: &mut egui::Ui, body_h: f32) {
        let full_w = ui.available_width();
        egui::Frame::NONE
            .fill(BG_MATTE)
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.set_min_size(Vec2::new(full_w - 16.0, body_h - 16.0));
                ui.set_max_size(Vec2::new(full_w - 16.0, body_h - 16.0));

                // Quick-import dropzone + folder buttons
                egui::Frame::NONE
                    .fill(Color32::from_rgb(30, 30, 30))
                    .stroke(Stroke::new(1.0_f32, BORDER_COL))
                    .corner_radius(2.0)
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            if icon_text_button(
                                ui,
                                VegasIcon::ImportMedia,
                                "Browse Media...",
                                "Pick videos, music, or images to import",
                                VEGAS_BLUE,
                            )
                            .clicked()
                            {
                                self.open_import_dialog(true);
                            }
                            if icon_text_button(
                                ui,
                                VegasIcon::OpenProject,
                                "Import Folder...",
                                "Import all supported media files from a folder",
                                Color32::from_rgb(52, 52, 52),
                            )
                            .clicked()
                            {
                                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                    if let Ok(entries) = std::fs::read_dir(&dir) {
                                        let mut paths = Vec::new();
                                        for e in entries.flatten() {
                                            let p = e.path();
                                            let ext = p
                                                .extension()
                                                .and_then(|s| s.to_str())
                                                .map(|s| s.to_ascii_lowercase())
                                                .unwrap_or_default();
                                            if matches!(
                                                ext.as_str(),
                                                "mp4"
                                                    | "mkv"
                                                    | "mov"
                                                    | "avi"
                                                    | "webm"
                                                    | "mp3"
                                                    | "wav"
                                                    | "flac"
                                                    | "ogg"
                                                    | "m4a"
                                                    | "png"
                                                    | "jpg"
                                                    | "jpeg"
                                                    | "webp"
                                            ) {
                                                paths.push(p);
                                            }
                                        }
                                        if !paths.is_empty() {
                                            self.import_media_paths(&paths, false);
                                            self.left_tab = LeftDockTab::ProjectMedia;
                                        }
                                    }
                                }
                            }
                            ui.label(
                                egui::RichText::new("or drop files anywhere into Regas")
                                    .size(11.0)
                                    .color(Color32::from_rgb(145, 145, 145)),
                            );
                        });
                    });

                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new("Imported File Paths")
                        .size(10.5)
                        .strong()
                        .color(Color32::from_rgb(155, 155, 155)),
                );
                ui.add_space(3.0);

                let assets = self.project.assets.clone();
                let mut to_add = None;
                egui::ScrollArea::vertical()
                    .id_salt("explorer_paths")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for a in &assets {
                            let sel = self.selected_asset_id == Some(a.id);
                            let resp = sidebar_row(
                                ui,
                                &format!("{}   ({})", a.name, a.path.display()),
                                sel,
                            );
                            if resp.clicked() {
                                self.selected_asset_id = Some(a.id);
                            }
                            if resp.double_clicked() {
                                to_add = Some(a.id);
                            }
                        }
                    });
                if let Some(aid) = to_add {
                    self.add_asset_to_timeline(aid, self.playhead_sec);
                }
            });
    }

    fn ui_tab_project_notes(&mut self, ui: &mut egui::Ui, body_h: f32) {
        let full_w = ui.available_width();
        let top_h = 26.0_f32;
        let editor_h = (body_h - top_h).max(40.0);

        egui::Frame::NONE
            .fill(BG_TOOLBAR)
            .stroke(Stroke::new(1.0_f32, BORDER_COL))
            .inner_margin(egui::Margin::symmetric(8, 2))
            .show(ui, |ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new((full_w - 16.0).max(100.0), top_h - 4.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.label(
                            egui::RichText::new("Project Notes")
                                .size(11.0)
                                .strong()
                                .color(Color32::from_rgb(212, 212, 212)),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .small_button("Clear")
                                .on_hover_text("Clear project notes")
                                .clicked()
                            {
                                self.project.project_notes.clear();
                                self.push_undo();
                            }
                            let chars = self.project.project_notes.chars().count();
                            ui.label(
                                egui::RichText::new(format!("{chars} chars"))
                                    .size(10.0)
                                    .color(Color32::from_rgb(142, 142, 142)),
                            );
                        });
                    },
                );
            });

        egui::Frame::NONE
            .fill(BG_MATTE)
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.set_min_size(Vec2::new(full_w - 16.0, editor_h - 16.0));
                ui.set_max_size(Vec2::new(full_w - 16.0, editor_h - 16.0));
                egui::ScrollArea::vertical()
                    .id_salt("project_notes_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let avail = ui.available_size();
                        ui.add_sized(
                            Vec2::new(avail.x.max(120.0), avail.y.max(80.0)),
                            egui::TextEdit::multiline(&mut self.project.project_notes)
                                .desired_width(f32::INFINITY)
                                .hint_text(
                                    "Write VEGAS project notes, beat sync timestamps, music cues, or export checklist...",
                                ),
                        );
                    });
            });
    }

    // =========================================================================
    // UPPER-RIGHT VEGAS 22 VIDEO PREVIEW WINDOW
    // =========================================================================
    fn ui_video_preview(&mut self, ui: &mut egui::Ui) {
        let total_h = ui.available_height();
        let full_w = ui.available_width();
        let top_bar_h = 28.0_f32;
        let transport_h = 28.0_f32;
        let info_h = 34.0_f32;
        let tab_bar_h = 26.0_f32;
        let canvas_h = (total_h - top_bar_h - transport_h - info_h - tab_bar_h).max(80.0);

        ui.spacing_mut().item_spacing.y = 0.0;

        // 1. Compact Preview Top Bar (fixed 28px height — never steals canvas space!)
        egui::Frame::NONE
            .fill(BG_TOOLBAR)
            .stroke(Stroke::new(1.0_f32, BORDER_COL))
            .inner_margin(egui::Margin::symmetric(6, 2))
            .show(ui, |ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new((full_w - 12.0).max(100.0), top_bar_h - 4.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        if icon_button(ui, VegasIcon::Gear, "Project Video Properties (Alt+Enter)")
                            .clicked()
                        {
                            self.show_props_modal = true;
                        }
                        icon_toggle(
                            ui,
                            &mut self.bypass_fx,
                            VegasIcon::FxBypass,
                            "Bypass Video FX (Shift+B)",
                        );
                        icon_toggle(
                            ui,
                            &mut self.split_compare,
                            VegasIcon::SplitCompare,
                            "Split Screen FX Compare",
                        );

                        egui::ComboBox::from_id_salt("prev_qual")
                            .selected_text(self.preview_quality.label())
                            .width(114.0)
                            .show_ui(ui, |ui| {
                                for q in [
                                    PreviewQuality::DraftQuarter,
                                    PreviewQuality::PreviewHalf,
                                    PreviewQuality::BestFull,
                                ] {
                                    ui.selectable_value(&mut self.preview_quality, q, q.label());
                                }
                            });

                        egui::ComboBox::from_id_salt("prev_zoom")
                            .selected_text(self.preview_zoom.label())
                            .width(56.0)
                            .show_ui(ui, |ui| {
                                for z in [
                                    PreviewZoom::Fit,
                                    PreviewZoom::Pct50,
                                    PreviewZoom::Pct100,
                                    PreviewZoom::Pct200,
                                ] {
                                    ui.selectable_value(&mut self.preview_zoom, z, z.label());
                                }
                            });

                        icon_toggle(
                            ui,
                            &mut self.show_safe_grid,
                            VegasIcon::Grid,
                            "Overlays / Safe Area Grid",
                        );
                        if icon_button(ui, VegasIcon::Camera, "Save Snapshot to File (PNG)")
                            .clicked()
                        {
                            self.save_preview_snapshot();
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let (badge, col) = if self.gpu_preview.is_some() {
                                ("GPU GLSL + CUDA", Color32::from_rgb(76, 224, 132))
                            } else {
                                ("CPU Preview", Color32::from_rgb(180, 180, 180))
                            };
                            ui.label(egui::RichText::new(badge).size(10.0).strong().color(col));
                        });
                    },
                );
            });

        // 2. Dark #161616 16:9 Video Viewport
        let (area_rect, _) =
            ui.allocate_exact_size(Vec2::new(full_w, canvas_h), egui::Sense::hover());
        let painter = ui.painter_at(area_rect);
        painter.rect_filled(area_rect, 0.0, BG_PREVIEW);

        let aspect = self.project.width as f32 / self.project.height.max(1) as f32;
        let pad = 6.0_f32;
        let mw = (area_rect.width() - pad * 2.0).max(64.0);
        let mh = (area_rect.height() - pad * 2.0).max(36.0);
        let (fit_w, fit_h) = if mw / mh > aspect {
            (mh * aspect, mh)
        } else {
            (mw, mw / aspect)
        };
        let (pw_px, ph_px) = self.preview_quality.dims();
        let (dw, dh) = match self.preview_zoom {
            PreviewZoom::Fit => (fit_w, fit_h),
            PreviewZoom::Pct50 => (fit_w * 0.5, fit_h * 0.5),
            PreviewZoom::Pct100 => (pw_px as f32, ph_px as f32),
            PreviewZoom::Pct200 => (pw_px as f32 * 2.0, ph_px as f32 * 2.0),
        };
        let vid_rect = Rect::from_center_size(area_rect.center(), Vec2::new(dw, dh));

        if let Some(ref gpu) = self.gpu_preview {
            painter.add(make_paint_callback(vid_rect, Arc::clone(gpu)));
        } else if let Some(ref tex) = self.preview_tex {
            painter.image(
                tex.id(),
                vid_rect,
                Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        painter.rect_stroke(
            vid_rect.intersect(area_rect),
            0.0,
            Stroke::new(1.0_f32, Color32::from_rgb(50, 50, 50)),
            egui::StrokeKind::Outside,
        );

        if self.show_safe_grid {
            let safe = vid_rect.shrink2(Vec2::new(vid_rect.width() * 0.05, vid_rect.height() * 0.05));
            let s = Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(120, 210, 255, 110));
            painter.rect_stroke(safe, 0.0, s, egui::StrokeKind::Inside);
            painter.line_segment(
                [
                    Pos2::new(vid_rect.center().x, vid_rect.top()),
                    Pos2::new(vid_rect.center().x, vid_rect.bottom()),
                ],
                s,
            );
            painter.line_segment(
                [
                    Pos2::new(vid_rect.left(), vid_rect.center().y),
                    Pos2::new(vid_rect.right(), vid_rect.center().y),
                ],
                s,
            );
        }

        // 3. Centered Compact Transport Strip directly underneath video
        egui::Frame::NONE
            .fill(Color32::from_rgb(28, 28, 28))
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(42, 42, 42)))
            .show(ui, |ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(full_w, transport_h),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        let group_w = 7.0 * 24.0 + 6.0 * 4.0;
                        let pad_x = ((full_w - group_w) * 0.5).max(4.0);
                        ui.add_space(pad_x);
                        ui.spacing_mut().item_spacing.x = 4.0;

                        icon_toggle(
                            ui,
                            &mut self.project.loop_enabled,
                            VegasIcon::Loop,
                            "Loop Playback (Q)",
                        );
                        if icon_button(ui, VegasIcon::GoStart, "Go to Start (Home)").clicked() {
                            self.seek_to(0.0);
                        }
                        if icon_button(ui, VegasIcon::PrevFrame, "Previous Frame (Left)").clicked()
                        {
                            self.seek_to(
                                (self.playhead_sec - 1.0 / self.project.fps.max(1.0)).max(0.0),
                            );
                        }
                        let (p_icon, p_col) = if self.is_playing {
                            (VegasIcon::Pause, Color32::from_rgb(198, 92, 36))
                        } else {
                            (VegasIcon::Play, VEGAS_BLUE)
                        };
                        if icon_button_accent(ui, p_icon, "Play / Pause (Enter / Space)", p_col)
                            .clicked()
                        {
                            self.toggle_play();
                        }
                        if icon_button(ui, VegasIcon::Stop, "Stop (K)").clicked() {
                            self.stop_playback();
                        }
                        if icon_button(ui, VegasIcon::NextFrame, "Next Frame (Right)").clicked() {
                            self.seek_to(self.playhead_sec + 1.0 / self.project.fps.max(1.0));
                        }
                        if icon_button(ui, VegasIcon::GoEnd, "Go to End (End)").clicked() {
                            let d = self.project.timeline_duration();
                            self.seek_to(d);
                        }
                    },
                );
            });

        // 4. Bottom 2-Column VEGAS Preview Info Footer
        let (pw, ph) = self.preview_quality.dims();
        let frame_num = (self.playhead_sec * self.project.fps.max(1.0)).floor() as u64;
        egui::Frame::NONE
            .fill(Color32::from_rgb(26, 26, 26))
            .inner_margin(egui::Margin::symmetric(8, 3))
            .show(ui, |ui| {
                ui.set_min_size(Vec2::new(full_w - 16.0, info_h - 6.0));
                ui.set_max_size(Vec2::new(full_w - 16.0, info_h - 6.0));
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(
                            egui::RichText::new(format!(
                                "Project: {}x{}x32, {:.3}p",
                                self.project.width, self.project.height, self.project.fps
                            ))
                            .size(10.0)
                            .color(Color32::from_rgb(172, 172, 172)),
                        );
                        ui.label(
                            egui::RichText::new(format!("Preview: {pw}x{ph}x32, 60.000p"))
                                .size(10.0)
                                .color(Color32::from_rgb(142, 142, 142)),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(
                                egui::RichText::new(format!("Frame: {frame_num}"))
                                    .size(10.0)
                                    .color(Color32::from_rgb(172, 172, 172)),
                            );
                            let disp = if self.gpu_preview.is_some() {
                                "Display: 60.0 fps (GPU)"
                            } else {
                                "Display: 60.0 fps (CPU)"
                            };
                            ui.label(
                                egui::RichText::new(disp)
                                    .size(10.0)
                                    .color(Color32::from_rgb(142, 142, 142)),
                            );
                        });
                    });
                });
            });

        // 5. Bottom Tab Strip ("Video Preview", aligned with left dock bottom tabs)
        egui::Frame::NONE
            .fill(Color32::from_rgb(26, 26, 26))
            .stroke(Stroke::new(1.0_f32, BORDER_COL))
            .show(ui, |ui| {
                ui.set_min_size(Vec2::new(full_w, tab_bar_h));
                ui.set_max_size(Vec2::new(full_w, tab_bar_h));
                ui.horizontal(|ui| {
                    let _ = paint_bottom_tab(ui, "Video Preview", true, tab_bar_h - 1.0);
                });
            });
    }

    // =========================================================================
    // LOWER DECK — EXACT VEGAS PRO 22 MULTI-TRACK TIMELINE
    // =========================================================================
    fn ui_timeline_dock(&mut self, ui: &mut egui::Ui) {
        let header_w = TIMELINE_HEADER_W;
        let ruler_h = 42.0_f32;
        let hscroll_h = 12.0_f32;

        let full_w = ui.available_width();
        let lane_w = (full_w - header_w).max(200.0);
        self.last_lane_width = lane_w;

        ui.spacing_mut().item_spacing.y = 0.0;

        // === TOP ROW: HUGE VEGAS 22 DIGITAL TIMECODE | RULER (42px tall) ===
        let mut ruler_left_x = ui.min_rect().left() + header_w;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;

            // Top of Left Column: HUGE VEGAS Digital Timecode (00:00:00.00)
            let (tc_rect, _) =
                ui.allocate_exact_size(Vec2::new(header_w, ruler_h), egui::Sense::hover());
            let tcp = ui.painter();
            tcp.rect_filled(tc_rect, 0.0, BG_MATTE);
            tcp.rect_stroke(
                tc_rect,
                0.0,
                Stroke::new(1.0_f32, BORDER_COL),
                egui::StrokeKind::Inside,
            );
            let tc_text = format_timecode(self.playhead_sec, self.project.fps);
            tcp.text(
                tc_rect.center(),
                egui::Align2::CENTER_CENTER,
                tc_text,
                egui::FontId::monospace(22.0),
                Color32::from_rgb(232, 234, 238),
            );

            // Timecode Ruler (42px tall)
            let (ruler_rect, ruler_resp) =
                ui.allocate_exact_size(Vec2::new(lane_w, ruler_h), egui::Sense::click_and_drag());
            ruler_left_x = ruler_rect.left();
            let rp = ui.painter_at(ruler_rect);
            rp.rect_filled(ruler_rect, 0.0, Color32::from_rgb(30, 30, 30));
            rp.line_segment(
                [ruler_rect.left_bottom(), ruler_rect.right_bottom()],
                Stroke::new(1.0_f32, BORDER_COL),
            );

            // Ruler Drag: Shift+Drag or top 12px strip drags Blue Loop Region; otherwise scrubs playhead
            if ruler_resp.drag_started() {
                if let Some(pos) = ruler_resp.interact_pointer_pos() {
                    let t = (self.scroll_x_sec
                        + ((pos.x - ruler_rect.left()) / self.px_per_sec) as f64)
                        .max(0.0);
                    let shift = ui.input(|i| i.modifiers.shift);
                    if shift || pos.y <= ruler_rect.top() + 12.0 {
                        self.dragging_loop_anchor = Some(t);
                        self.project.loop_in_sec = t;
                        self.project.loop_out_sec = t;
                    } else {
                        self.seek_to(t);
                    }
                }
            } else if ruler_resp.dragged() {
                if let Some(pos) = ruler_resp.interact_pointer_pos() {
                    let t = (self.scroll_x_sec
                        + ((pos.x - ruler_rect.left()) / self.px_per_sec) as f64)
                        .max(0.0);
                    if let Some(anchor) = self.dragging_loop_anchor {
                        self.project.loop_in_sec = anchor.min(t);
                        self.project.loop_out_sec = anchor.max(t);
                    } else {
                        self.seek_to(t);
                    }
                }
            } else if ruler_resp.clicked() {
                if let Some(pos) = ruler_resp.interact_pointer_pos() {
                    let t = (self.scroll_x_sec
                        + ((pos.x - ruler_rect.left()) / self.px_per_sec) as f64)
                        .max(0.0);
                    self.seek_to(t);
                }
            }
            if self.dragging_loop_anchor.is_some() && !ui.input(|i| i.pointer.primary_down()) {
                if self.project.loop_out_sec > self.project.loop_in_sec + 0.05 {
                    self.project.loop_enabled = true;
                    let dur = self.project.loop_out_sec - self.project.loop_in_sec;
                    self.push_undo();
                    self.set_status(format!("Loop Region: +{dur:.2}s"), false);
                }
                self.dragging_loop_anchor = None;
            }

            // Ruler Right-Click Context Menu
            ruler_resp.context_menu(|ui| {
                if menu_item(ui, "Paste", "Ctrl+V") {
                    self.paste_clip_at_playhead();
                    ui.close_menu();
                }
                if menu_item(ui, "Insert Marker", "M") {
                    self.insert_marker_at_playhead();
                    ui.close_menu();
                }
                ui.separator();
                if menu_item(ui, "Set Loop In", "I") {
                    self.project.loop_in_sec = self.playhead_sec;
                    if self.project.loop_out_sec <= self.project.loop_in_sec {
                        self.project.loop_out_sec = self.project.timeline_duration();
                    }
                    self.push_undo();
                    ui.close_menu();
                }
                if menu_item(ui, "Set Loop Out", "O") {
                    self.project.loop_out_sec = self.playhead_sec;
                    if self.project.loop_out_sec < self.project.loop_in_sec {
                        self.project.loop_in_sec = 0.0;
                    }
                    self.push_undo();
                    ui.close_menu();
                }
                if ui.button("Clear Loop Region").clicked() {
                    self.clear_loop_region();
                    ui.close_menu();
                }
            });

            // Major & minor ticks
            let step_sec = if self.px_per_sec > 140.0 {
                0.5
            } else if self.px_per_sec > 65.0 {
                1.0
            } else if self.px_per_sec > 28.0 {
                2.0
            } else {
                5.0
            };
            let start_tick = (self.scroll_x_sec / step_sec).floor() * step_sec;
            let end_sec = self.scroll_x_sec + (lane_w / self.px_per_sec) as f64 + step_sec;
            let mut ts = start_tick.max(0.0);
            while ts <= end_sec {
                let x = ruler_rect.left() + ((ts - self.scroll_x_sec) as f32) * self.px_per_sec;
                rp.line_segment(
                    [
                        Pos2::new(x, ruler_rect.bottom() - 12.0),
                        Pos2::new(x, ruler_rect.bottom()),
                    ],
                    Stroke::new(1.0_f32, Color32::from_rgb(130, 130, 130)),
                );
                // Minor ticks
                for sub in 1..4 {
                    let mx = x + (step_sec as f32 * (sub as f32 / 4.0)) * self.px_per_sec;
                    if mx <= ruler_rect.right() {
                        rp.line_segment(
                            [
                                Pos2::new(mx, ruler_rect.bottom() - 5.0),
                                Pos2::new(mx, ruler_rect.bottom()),
                            ],
                            Stroke::new(1.0_f32, Color32::from_rgb(76, 76, 76)),
                        );
                    }
                }
                let mins = (ts.floor() as u64) / 60;
                let secs = ts - (mins * 60) as f64;
                let lbl = if step_sec < 1.0 {
                    format!("{mins:02}:{secs:04.1}")
                } else {
                    format!("{mins:02}:{:02}", secs.floor() as u64)
                };
                rp.text(
                    Pos2::new(x + 3.0, ruler_rect.bottom() - 25.0),
                    egui::Align2::LEFT_TOP,
                    lbl,
                    egui::FontId::monospace(10.0),
                    Color32::from_rgb(172, 172, 172),
                );
                ts += step_sec;
            }

            // Blue Loop Region Bar + Floating VEGAS Duration Pill (+37.17s)
            if self.project.loop_out_sec > self.project.loop_in_sec + 0.05 {
                let lx0 = ruler_rect.left()
                    + ((self.project.loop_in_sec - self.scroll_x_sec) as f32) * self.px_per_sec;
                let lx1 = ruler_rect.left()
                    + ((self.project.loop_out_sec - self.scroll_x_sec) as f32) * self.px_per_sec;
                rp.rect_filled(
                    Rect::from_min_max(
                        Pos2::new(lx0, ruler_rect.top()),
                        Pos2::new(lx1, ruler_rect.top() + 7.0),
                    ),
                    0.0,
                    VEGAS_BLUE_BRIGHT,
                );
                // Loop start/end markers
                rp.rect_filled(
                    Rect::from_min_size(Pos2::new(lx0, ruler_rect.top()), Vec2::new(3.0, 12.0)),
                    0.0,
                    Color32::from_rgb(112, 198, 255),
                );
                rp.rect_filled(
                    Rect::from_min_size(
                        Pos2::new(lx1 - 3.0, ruler_rect.top()),
                        Vec2::new(3.0, 12.0),
                    ),
                    0.0,
                    Color32::from_rgb(112, 198, 255),
                );

                // Floating duration pill right along the blue loop bar
                let loop_dur = self.project.loop_out_sec - self.project.loop_in_sec;
                let pill_txt = format!("+{loop_dur:.2}s");
                let pill_w = pill_txt.len() as f32 * 5.8 + 10.0;
                let vis_l = lx0.max(ruler_rect.left() + 2.0);
                let vis_r = lx1.min(ruler_rect.right() - 2.0);
                if vis_r > vis_l + 18.0 {
                    let cx = ((vis_l + vis_r) * 0.5).clamp(
                        ruler_rect.left() + pill_w * 0.5 + 2.0,
                        ruler_rect.right() - pill_w * 0.5 - 2.0,
                    );
                    let pill_rect = Rect::from_center_size(
                        Pos2::new(cx, ruler_rect.top() + 14.5),
                        Vec2::new(pill_w, 13.5),
                    );
                    rp.rect_filled(pill_rect, 2.5, Color32::from_rgb(20, 88, 168));
                    rp.rect_stroke(
                        pill_rect,
                        2.5,
                        Stroke::new(0.9_f32, Color32::from_rgb(92, 180, 255)),
                        egui::StrokeKind::Inside,
                    );
                    rp.text(
                        pill_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        pill_txt,
                        egui::FontId::monospace(9.5),
                        Color32::WHITE,
                    );
                }
            }

            // VEGAS Orange Markers (M)
            for m in &self.project.markers {
                let mx =
                    ruler_rect.left() + ((m.time_sec - self.scroll_x_sec) as f32) * self.px_per_sec;
                if mx >= ruler_rect.left() && mx <= ruler_rect.right() {
                    let flag = Rect::from_min_size(
                        Pos2::new(mx, ruler_rect.top() + 2.0),
                        Vec2::new(16.0, 14.0),
                    );
                    rp.rect_filled(flag, 1.5, Color32::from_rgb(235, 138, 32));
                    rp.text(
                        flag.center(),
                        egui::Align2::CENTER_CENTER,
                        &m.label,
                        egui::FontId::proportional(9.5),
                        Color32::BLACK,
                    );
                }
            }

            // Cyan/Blue Playhead Handle on Ruler
            let ph_x = ruler_rect.left()
                + ((self.playhead_sec - self.scroll_x_sec) as f32) * self.px_per_sec;
            if ph_x >= ruler_rect.left() && ph_x <= ruler_rect.right() {
                let head = vec![
                    Pos2::new(ph_x - 6.0, ruler_rect.bottom() - 12.0),
                    Pos2::new(ph_x + 6.0, ruler_rect.bottom() - 12.0),
                    Pos2::new(ph_x + 6.0, ruler_rect.bottom() - 5.0),
                    Pos2::new(ph_x, ruler_rect.bottom()),
                    Pos2::new(ph_x - 6.0, ruler_rect.bottom() - 5.0),
                ];
                rp.add(egui::Shape::convex_polygon(
                    head,
                    Color32::from_rgb(42, 182, 255),
                    Stroke::NONE,
                ));
            }
        });

        // === SCROLLABLE TRACK HEADERS + LANES ===
        let track_count = self.project.tracks.len();
        let mut pending_track_action: Option<TrackAction> = None;
        let mut track_lane_rects: Vec<(usize, TrackKind, Rect)> = Vec::with_capacity(track_count);
        let lane_left_origin_x = ruler_left_x;
        let tracks_scroll_h = (ui.available_height() - hscroll_h).max(60.0);

        ui.allocate_ui_with_layout(
            Vec2::new(full_w, tracks_scroll_h),
            egui::Layout::top_down(egui::Align::LEFT),
            |ui| {
                ui.set_min_size(Vec2::new(full_w, tracks_scroll_h));
                ui.set_max_size(Vec2::new(full_w, tracks_scroll_h));

                egui::ScrollArea::vertical()
                    .id_salt("vegas_tracks_vscroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        // Wheel zoom / Shift+wheel horizontal scroll over timeline
                        let hover_scroll = ui.input(|i| i.smooth_scroll_delta);
                        let shift_down = ui.input(|i| i.modifiers.shift);
                        if ui.ui_contains_pointer() && hover_scroll.y.abs() > 0.5 {
                            if shift_down {
                                self.scroll_x_sec = (self.scroll_x_sec
                                    - (hover_scroll.y / self.px_per_sec) as f64)
                                    .max(0.0);
                            } else {
                                let factor = if hover_scroll.y > 0.0 { 1.12 } else { 1.0 / 1.12 };
                                self.px_per_sec = (self.px_per_sec * factor).clamp(8.0, 400.0);
                            }
                        }

                        for ti in 0..track_count {
                            let tr_id = self.project.tracks[ti].id;
                            let tr_kind = self.project.tracks[ti].kind;
                            let tr_h = self.project.tracks[ti].height;
                            let accent = match tr_kind {
                                TrackKind::Video => VIDEO_LAVENDER,
                                TrackKind::Audio => AUDIO_ROSE,
                            };

                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;

                                // === LEFT VEGAS 22 TRACK HEADER (exact TIMELINE_HEADER_W) ===
                                ui.allocate_ui_with_layout(
                                    Vec2::new(header_w, tr_h),
                                    egui::Layout::left_to_right(egui::Align::TOP),
                                    |ui| {
                                        ui.set_min_size(Vec2::new(header_w, tr_h));
                                        ui.set_max_size(Vec2::new(header_w, tr_h));

                                        let hdr_rect = Rect::from_min_size(
                                            ui.min_rect().min,
                                            Vec2::new(header_w, tr_h),
                                        );
                                        let hdr_resp = ui.interact(
                                            hdr_rect,
                                            ui.id().with(("track_hdr_ctx", tr_id, ti)),
                                            egui::Sense::click(),
                                        );
                                        hdr_resp.context_menu(|ui| {
                                            ui_track_menu_items(
                                                ui,
                                                ti,
                                                track_count,
                                                &mut pending_track_action,
                                            );
                                        });

                                        ui.painter().rect_filled(hdr_rect, 0.0, BG_HEADER);
                                        ui.painter().rect_stroke(
                                            hdr_rect,
                                            0.0,
                                            Stroke::new(1.0_f32, BORDER_COL),
                                            egui::StrokeKind::Inside,
                                        );

                                        // 12px lavender (Video) or dusty rose (Audio) color strip with `...` menu button
                                        let strip_rect = Rect::from_min_size(
                                            hdr_rect.min,
                                            Vec2::new(12.0, tr_h),
                                        );
                                        ui.painter().rect_filled(strip_rect, 0.0, accent);

                                        let dots_rect = Rect::from_min_size(
                                            hdr_rect.min + Vec2::new(0.0, 2.0),
                                            Vec2::new(12.0, 22.0),
                                        );
                                        let dots_resp = ui
                                            .interact(
                                                dots_rect,
                                                ui.id().with(("track_dots_btn", tr_id, ti)),
                                                egui::Sense::click(),
                                            )
                                            .on_hover_text("Track Options Menu");
                                        if dots_resp.hovered() {
                                            ui.painter().rect_filled(
                                                dots_rect.shrink(1.0),
                                                1.5,
                                                Color32::from_rgba_unmultiplied(255, 255, 255, 42),
                                            );
                                        }
                                        paint_icon(
                                            ui.painter(),
                                            dots_rect.shrink2(Vec2::new(1.5, 4.0)),
                                            VegasIcon::DotsVert,
                                            if dots_resp.hovered() {
                                                Color32::WHITE
                                            } else {
                                                Color32::from_rgba_unmultiplied(255, 255, 255, 195)
                                            },
                                        );
                                        let popup_id = ui.make_persistent_id(("tr_dots_pop", tr_id, ti));
                                        if dots_resp.clicked() {
                                            ui.memory_mut(|m| m.toggle_popup(popup_id));
                                        }
                                        egui::popup_below_widget(
                                            ui,
                                            popup_id,
                                            &dots_resp,
                                            egui::PopupCloseBehavior::CloseOnClick,
                                            |ui| {
                                                ui.set_min_width(148.0);
                                                ui_track_menu_items(
                                                    ui,
                                                    ti,
                                                    track_count,
                                                    &mut pending_track_action,
                                                );
                                            },
                                        );

                                        let vu_area_w = if tr_kind == TrackKind::Audio {
                                            46.0_f32
                                        } else {
                                            0.0_f32
                                        };
                                        let ctrl_w = header_w - 14.0 - vu_area_w;

                                        ui.horizontal(|ui| {
                                            ui.add_space(15.0);
                                            ui.allocate_ui_with_layout(
                                                Vec2::new(ctrl_w - 4.0, tr_h),
                                                egui::Layout::top_down(egui::Align::LEFT),
                                                |ui| {
                                                    ui.add_space(4.0);
                                                    ui.spacing_mut().item_spacing.y = 4.0;
                                                    let tr = &mut self.project.tracks[ti];
                                                    ui.horizontal(|ui| {
                                                        ui.spacing_mut().item_spacing.x = 3.0;
                                                        ui.label(
                                                            egui::RichText::new(format!(
                                                                "{}",
                                                                ti + 1
                                                            ))
                                                            .strong()
                                                            .size(11.0)
                                                            .color(accent),
                                                        );
                                                        let name_w = if tr_kind == TrackKind::Audio
                                                        {
                                                            74.0
                                                        } else {
                                                            124.0
                                                        };
                                                        ui.add(
                                                            egui::TextEdit::singleline(
                                                                &mut tr.name,
                                                            )
                                                            .desired_width(name_w)
                                                            .font(egui::TextStyle::Small),
                                                        );

                                                        // Iconic VEGAS orange Record Arm dot on Audio tracks
                                                        if tr_kind == TrackKind::Audio {
                                                            let armed = self
                                                                .record_armed_tracks
                                                                .contains(&tr_id);
                                                            let (rec_rect, rec_resp) = ui
                                                                .allocate_exact_size(
                                                                    Vec2::splat(16.0),
                                                                    egui::Sense::click(),
                                                                );
                                                            let rp = ui.painter();
                                                            rp.circle_filled(
                                                                rec_rect.center(),
                                                                5.2,
                                                                if armed {
                                                                    Color32::from_rgb(238, 122, 30)
                                                                } else {
                                                                    Color32::from_rgb(108, 62, 34)
                                                                },
                                                            );
                                                            rp.circle_stroke(
                                                                rec_rect.center(),
                                                                5.8,
                                                                Stroke::new(
                                                                    1.0_f32,
                                                                    if armed {
                                                                        Color32::from_rgb(255, 190, 96)
                                                                    } else {
                                                                        Color32::from_rgb(148, 86, 46)
                                                                    },
                                                                ),
                                                            );
                                                            if rec_resp
                                                                .on_hover_text("Arm for Record")
                                                                .clicked()
                                                            {
                                                                if armed {
                                                                    self.record_armed_tracks
                                                                        .remove(&tr_id);
                                                                } else {
                                                                    self.record_armed_tracks
                                                                        .insert(tr_id);
                                                                }
                                                            }
                                                        }

                                                        let m_btn = egui::Button::new(
                                                            egui::RichText::new("M")
                                                                .size(10.0)
                                                                .strong()
                                                                .color(Color32::WHITE),
                                                        )
                                                        .min_size(Vec2::new(18.0, 18.0))
                                                        .fill(if tr.muted {
                                                            Color32::from_rgb(185, 52, 52)
                                                        } else {
                                                            Color32::from_rgb(54, 54, 54)
                                                        });
                                                        if ui
                                                            .add(m_btn)
                                                            .on_hover_text("Mute Track")
                                                            .clicked()
                                                        {
                                                            tr.muted = !tr.muted;
                                                        }
                                                        let s_btn = egui::Button::new(
                                                            egui::RichText::new("S")
                                                                .size(10.0)
                                                                .strong()
                                                                .color(Color32::WHITE),
                                                        )
                                                        .min_size(Vec2::new(18.0, 18.0))
                                                        .fill(if tr.solo {
                                                            Color32::from_rgb(205, 152, 24)
                                                        } else {
                                                            Color32::from_rgb(54, 54, 54)
                                                        });
                                                        if ui
                                                            .add(s_btn)
                                                            .on_hover_text("Solo Track")
                                                            .clicked()
                                                        {
                                                            tr.solo = !tr.solo;
                                                        }
                                                        if track_count > 2
                                                            && icon_button_sm(
                                                                ui,
                                                                VegasIcon::CloseX,
                                                                "Remove Track",
                                                            )
                                                            .clicked()
                                                        {
                                                            pending_track_action =
                                                                Some(TrackAction::Delete(ti));
                                                        }
                                                    });

                                                    // Row 2: Level (Video) or Vol + Pan (Audio)
                                                    let tr = &mut self.project.tracks[ti];
                                                    if tr.kind == TrackKind::Video {
                                                        ui.horizontal(|ui| {
                                                            ui.spacing_mut().slider_width = 142.0;
                                                            ui.label(
                                                                egui::RichText::new(format!(
                                                                    "Level: {:.0}%",
                                                                    tr.level * 100.0
                                                                ))
                                                                .size(10.0)
                                                                .color(Color32::from_rgb(
                                                                    176, 176, 176,
                                                                )),
                                                            );
                                                            ui.add(
                                                                egui::Slider::new(
                                                                    &mut tr.level,
                                                                    0.0..=1.0,
                                                                )
                                                                .show_value(false),
                                                            );
                                                        });
                                                    } else {
                                                        ui.horizontal(|ui| {
                                                            ui.spacing_mut().item_spacing.x = 3.0;
                                                            ui.spacing_mut().slider_width = 58.0;
                                                            ui.label(
                                                                egui::RichText::new("Vol")
                                                                    .size(10.0)
                                                                    .color(Color32::from_rgb(
                                                                        172, 172, 172,
                                                                    )),
                                                            );
                                                            ui.add(
                                                                egui::Slider::new(
                                                                    &mut tr.level,
                                                                    0.0..=2.0,
                                                                )
                                                                .show_value(false),
                                                            );
                                                            ui.label(
                                                                egui::RichText::new("Pan")
                                                                    .size(10.0)
                                                                    .color(Color32::from_rgb(
                                                                        172, 172, 172,
                                                                    )),
                                                            );
                                                            ui.add(
                                                                egui::Slider::new(
                                                                    &mut tr.pan,
                                                                    -1.0..=1.0,
                                                                )
                                                                .show_value(false),
                                                            );
                                                        });
                                                    }
                                                },
                                            );

                                            // Audio Track Right Edge: Live Peak dB + Scale Labels (-10, 24, 48) + Vertical Green Stereo VU
                                            if tr_kind == TrackKind::Audio {
                                                let tr_ref = &self.project.tracks[ti];
                                                let gain_scale = if tr_ref.muted || self.master_muted {
                                                    0.0
                                                } else {
                                                    tr_ref.level.clamp(0.0, 1.5)
                                                };
                                                let pan_l = (1.0 - tr_ref.pan.max(0.0)).clamp(0.0, 1.0);
                                                let pan_r = (1.0 + tr_ref.pan.min(0.0)).clamp(0.0, 1.0);
                                                let pk_l = (self.audio.current_peak_l * gain_scale * pan_l)
                                                    .clamp(0.0, 1.0);
                                                let pk_r = (self.audio.current_peak_r * gain_scale * pan_r)
                                                    .clamp(0.0, 1.0);
                                                let peak_max = pk_l.max(pk_r);

                                                // dB scale column (-10, 24, 48) + live peak readout at top
                                                let scale_rect = Rect::from_min_max(
                                                    Pos2::new(
                                                        hdr_rect.right() - 46.0,
                                                        hdr_rect.top() + 2.0,
                                                    ),
                                                    Pos2::new(
                                                        hdr_rect.right() - 25.0,
                                                        hdr_rect.bottom() - 2.0,
                                                    ),
                                                );
                                                let sp = ui.painter();
                                                let db_txt = format_peak_db(peak_max);
                                                let db_col = if peak_max > 0.85 {
                                                    Color32::from_rgb(245, 92, 92)
                                                } else if peak_max > 0.01 {
                                                    Color32::from_rgb(138, 224, 152)
                                                } else {
                                                    Color32::from_rgb(132, 132, 132)
                                                };
                                                sp.text(
                                                    Pos2::new(scale_rect.right() - 1.0, scale_rect.top() + 5.0),
                                                    egui::Align2::RIGHT_CENTER,
                                                    db_txt,
                                                    egui::FontId::monospace(8.5),
                                                    db_col,
                                                );
                                                let sh = (scale_rect.height() - 14.0).max(20.0);
                                                for (frac, lbl) in [(0.18_f32, "-10"), (0.54, "24"), (0.88, "48")] {
                                                    let ly = scale_rect.top() + 13.0 + sh * frac;
                                                    sp.text(
                                                        Pos2::new(scale_rect.right() - 1.0, ly),
                                                        egui::Align2::RIGHT_CENTER,
                                                        lbl,
                                                        egui::FontId::monospace(8.0),
                                                        Color32::from_rgb(112, 112, 112),
                                                    );
                                                }

                                                let vu_rect = Rect::from_min_max(
                                                    Pos2::new(
                                                        hdr_rect.right() - 23.0,
                                                        hdr_rect.top() + 3.0,
                                                    ),
                                                    Pos2::new(
                                                        hdr_rect.right() - 3.0,
                                                        hdr_rect.bottom() - 3.0,
                                                    ),
                                                );
                                                paint_vertical_stereo_vu(
                                                    ui.painter(),
                                                    vu_rect,
                                                    pk_l,
                                                    pk_r,
                                                );
                                            }
                                        });
                                    },
                                );

                                // === RIGHT TRACK LANE ===
                                let (lane_rect, lane_resp) = ui.allocate_exact_size(
                                    Vec2::new(lane_w, tr_h),
                                    egui::Sense::click_and_drag(),
                                );
                                track_lane_rects.push((ti, tr_kind, lane_rect));

                                let p = ui.painter_at(lane_rect);
                                let lane_bg = if ti % 2 == 0 {
                                    BG_LANE_EVEN
                                } else {
                                    BG_LANE_ODD
                                };
                                p.rect_filled(lane_rect, 0.0, lane_bg);
                                p.line_segment(
                                    [lane_rect.left_bottom(), lane_rect.right_bottom()],
                                    Stroke::new(1.0_f32, Color32::from_rgb(42, 42, 42)),
                                );

                                let clips_snap = self.project.tracks[ti].clips.clone();
                                let audio_cache = self.audio.cache.lock().unwrap();
                                let mut fx_pill_rects: Vec<(u64, Rect)> = Vec::new();
                                let mut pancrop_pill_rects: Vec<(u64, Rect)> = Vec::new();

                                for clip in &clips_snap {
                                    let x0 = lane_rect.left()
                                        + ((clip.start_sec - self.scroll_x_sec) as f32)
                                            * self.px_per_sec;
                                    let x1 = lane_rect.left()
                                        + ((clip.end_sec() - self.scroll_x_sec) as f32)
                                            * self.px_per_sec;
                                    if x1 < lane_rect.left() || x0 > lane_rect.right() {
                                        continue;
                                    }
                                    let crect = Rect::from_min_max(
                                        Pos2::new(x0, lane_rect.top() + 2.0),
                                        Pos2::new(x1.max(x0 + 6.0), lane_rect.bottom() - 2.0),
                                    );
                                    let is_sel = self.is_clip_selected(clip.id);
                                    let alpha_dim = if clip.muted { 110u8 } else { 255u8 };

                                    let base_fill = if clip.text_gen.is_some() {
                                        if is_sel {
                                            Color32::from_rgb(98, 76, 148)
                                        } else {
                                            Color32::from_rgb(72, 58, 108)
                                        }
                                    } else if tr_kind == TrackKind::Video {
                                        Color32::from_rgb(26, 26, 28)
                                    } else if is_sel {
                                        AUDIO_CLIP_SEL
                                    } else {
                                        AUDIO_CLIP_BG
                                    };
                                    let fill_col = Color32::from_rgba_unmultiplied(
                                        base_fill.r(),
                                        base_fill.g(),
                                        base_fill.b(),
                                        alpha_dim,
                                    );

                                    p.rect_filled(crect, 2.0, fill_col);

                                    // Video clips: edge-to-edge crisp thumbnail filmstrip
                                    if tr_kind == TrackKind::Video {
                                        if let Some(aid) = clip.asset_id {
                                            if let Some(strips) = self.filmstrip_tex.get(&aid) {
                                                if !strips.is_empty() && crect.width() > 24.0 {
                                                    let thumb_h = (crect.height() - 2.0).max(16.0);
                                                    let thumb_w = thumb_h * (16.0 / 9.0);
                                                    let count = ((crect.width() / thumb_w).ceil()
                                                        as usize)
                                                        .clamp(1, 28);
                                                    let img_alpha =
                                                        if clip.muted { 105 } else { 232 };
                                                    for k in 0..count {
                                                        let tx0 = crect.left() + k as f32 * thumb_w;
                                                        let tx1 = (tx0 + thumb_w).min(crect.right());
                                                        if tx1 <= tx0 + 2.0 {
                                                            break;
                                                        }
                                                        let tidx = (k * strips.len() / count)
                                                            .min(strips.len() - 1);
                                                        let trect = Rect::from_min_max(
                                                            Pos2::new(tx0, crect.top() + 1.0),
                                                            Pos2::new(tx1, crect.bottom() - 1.0),
                                                        );
                                                        p.image(
                                                            strips[tidx].id(),
                                                            trect,
                                                            Rect::from_min_max(
                                                                Pos2::new(0.0, 0.0),
                                                                Pos2::new(1.0, 1.0),
                                                            ),
                                                            Color32::from_rgba_unmultiplied(
                                                                255, 255, 255, img_alpha,
                                                            ),
                                                        );
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    // Audio clips: crisp light-pink/white centered PCM waveform
                                    if tr_kind == TrackKind::Audio {
                                        if let Some(aid) = clip.asset_id {
                                            if let Some(dec) = audio_cache.get(&aid) {
                                                let wave_mid = crect.center().y;
                                                let half_h =
                                                    ((crect.height() - 10.0) * 0.44).max(4.0);
                                                let vis_x0 = crect.left().max(lane_rect.left());
                                                let vis_x1 = crect.right().min(lane_rect.right());
                                                let wave_col = if clip.muted {
                                                    Color32::from_rgba_unmultiplied(
                                                        AUDIO_WAVE.r(),
                                                        AUDIO_WAVE.g(),
                                                        AUDIO_WAVE.b(),
                                                        110,
                                                    )
                                                } else {
                                                    AUDIO_WAVE
                                                };
                                                p.line_segment(
                                                    [
                                                        Pos2::new(vis_x0, wave_mid),
                                                        Pos2::new(vis_x1, wave_mid),
                                                    ],
                                                    Stroke::new(
                                                        0.8_f32,
                                                        Color32::from_rgba_unmultiplied(
                                                            245, 221, 228, 70,
                                                        ),
                                                    ),
                                                );
                                                let mut px = vis_x0;
                                                while px < vis_x1 {
                                                    let local_s =
                                                        ((px - crect.left()) / self.px_per_sec)
                                                            as f64;
                                                    let src_s =
                                                        clip.source_in_sec + local_s * clip.speed;
                                                    let pidx = (src_s * 80.0).round() as usize;
                                                    let amp = dec
                                                        .peaks
                                                        .get(pidx)
                                                        .copied()
                                                        .unwrap_or(0.0)
                                                        .min(1.0);
                                                    let h_bar = (amp * half_h).max(1.0);
                                                    p.line_segment(
                                                        [
                                                            Pos2::new(px, wave_mid - h_bar),
                                                            Pos2::new(px, wave_mid + h_bar),
                                                        ],
                                                        Stroke::new(1.2_f32, wave_col),
                                                    );
                                                    px += 2.0;
                                                }
                                            }
                                        }
                                    }

                                    // Direct Clip Opacity (Video) / Volume (Audio) Envelope Line
                                    let env_frac = if tr_kind == TrackKind::Video {
                                        clip.opacity.clamp(0.0, 1.0)
                                    } else {
                                        ((clip.gain_db + 24.0) / 36.0).clamp(0.0, 1.0)
                                    };
                                    let env_y = (crect.bottom() - 3.0)
                                        - env_frac * (crect.height() - 6.0).max(1.0);
                                    let env_col = if tr_kind == TrackKind::Video {
                                        Color32::from_rgba_unmultiplied(64, 168, 255, 190)
                                    } else {
                                        Color32::from_rgba_unmultiplied(86, 198, 255, 195)
                                    };
                                    p.line_segment(
                                        [
                                            Pos2::new(crect.left() + 1.0, env_y),
                                            Pos2::new(crect.right() - 1.0, env_y),
                                        ],
                                        Stroke::new(1.5_f32, env_col),
                                    );

                                    // Top-left dark translucent filename pill (+ Muted / Reversed / Resample / Speed tags)
                                    let mut title = clip.name.clone();
                                    if tr_kind == TrackKind::Video && clip.asset_id.is_some() {
                                        title.push_str(&format!(
                                            " [{}]",
                                            clip.resample.short_badge()
                                        ));
                                    }
                                    if (clip.speed - 1.0).abs() > 0.01 {
                                        title.push_str(&format!(" {:.2}x", clip.speed));
                                    }
                                    if clip.reversed {
                                        title.push_str(" [REV]");
                                    }
                                    if clip.muted {
                                        title.push_str(" [MUTED]");
                                    }
                                    let max_pill_w = if clip.locked {
                                        (crect.width() - 24.0).max(18.0)
                                    } else {
                                        (crect.width() - 6.0).max(18.0)
                                    };
                                    let pill_w =
                                        (title.len() as f32 * 5.8 + 10.0).min(max_pill_w).max(18.0);
                                    if crect.width() > 26.0 {
                                        let pill = Rect::from_min_size(
                                            Pos2::new(crect.left() + 3.0, crect.top() + 3.0),
                                            Vec2::new(pill_w, 15.0),
                                        );
                                        p.rect_filled(
                                            pill,
                                            2.0,
                                            Color32::from_rgba_unmultiplied(12, 12, 14, 192),
                                        );
                                        p.text(
                                            Pos2::new(pill.left() + 4.0, pill.center().y),
                                            egui::Align2::LEFT_CENTER,
                                            title,
                                            egui::FontId::proportional(10.0),
                                            if clip.muted {
                                                Color32::from_rgb(172, 172, 178)
                                            } else {
                                                Color32::from_rgb(238, 238, 240)
                                            },
                                        );
                                    }

                                    // Locked badge top-right
                                    if clip.locked && crect.width() > 24.0 {
                                        let lock_rect = Rect::from_min_size(
                                            Pos2::new(crect.right() - 18.0, crect.top() + 3.0),
                                            Vec2::new(15.0, 15.0),
                                        );
                                        p.rect_filled(
                                            lock_rect,
                                            2.0,
                                            Color32::from_rgba_unmultiplied(24, 20, 12, 220),
                                        );
                                        paint_icon(
                                            &p,
                                            lock_rect.shrink(2.5),
                                            VegasIcon::Lock,
                                            VIDEO_CLIP_SEL_GOLD,
                                        );
                                    }

                                    // Clickable bottom-right `...` (Pan/Crop) AND `fx` mini-pills on Video clips!
                                    if tr_kind == TrackKind::Video && crect.width() > 38.0 {
                                        let fx_rect = Rect::from_min_max(
                                            Pos2::new(crect.right() - 24.0, crect.bottom() - 16.0),
                                            Pos2::new(crect.right() - 3.0, crect.bottom() - 3.0),
                                        );
                                        let fx_active = clip.fx.enabled
                                            && (clip.fx.glow_enabled
                                                || (clip.fx.contrast - 1.0).abs() > 0.02
                                                || (clip.fx.saturation - 1.0).abs() > 0.02
                                                || clip.fx.hue_shift.abs() > 1.0
                                                || clip.fx.temperature.abs() > 0.02
                                                || clip.fx.grayscale > 0.02
                                                || clip.fx.invert
                                                || clip.fx.chroma_aberration > 0.02
                                                || clip.fx.mirror_x
                                                || clip.fx.mirror_y
                                                || clip.fx.pixelate > 0.02
                                                || clip.fx.blur_radius > 0.1
                                                || clip.fx.sharpen > 0.05
                                                || clip.fx.vignette > 0.02
                                                || clip.resample == ResampleMode::WeightedBlend
                                                || clip.resample == ResampleMode::InterpolateBlend);
                                        p.rect_filled(
                                            fx_rect,
                                            2.0,
                                            if fx_active {
                                                Color32::from_rgba_unmultiplied(28, 122, 68, 225)
                                            } else {
                                                Color32::from_rgba_unmultiplied(26, 26, 28, 210)
                                            },
                                        );
                                        p.rect_stroke(
                                            fx_rect,
                                            2.0,
                                            Stroke::new(
                                                0.8_f32,
                                                Color32::from_rgba_unmultiplied(255, 255, 255, 80),
                                            ),
                                            egui::StrokeKind::Inside,
                                        );
                                        p.text(
                                            fx_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            "fx",
                                            egui::FontId::proportional(9.5),
                                            Color32::WHITE,
                                        );
                                        fx_pill_rects.push((clip.id, fx_rect));

                                        if crect.width() > 62.0 {
                                            let pc_rect = Rect::from_min_max(
                                                Pos2::new(
                                                    crect.right() - 48.0,
                                                    crect.bottom() - 16.0,
                                                ),
                                                Pos2::new(
                                                    crect.right() - 26.0,
                                                    crect.bottom() - 3.0,
                                                ),
                                            );
                                            let pc_active = clip.pan_crop.animate
                                                || (clip.pan_crop.zoom - 1.0).abs() > 0.02
                                                || clip.pan_crop.pan_x.abs() > 0.01
                                                || clip.pan_crop.pan_y.abs() > 0.01
                                                || clip.pan_crop.rotation_deg.abs() > 0.2;
                                            p.rect_filled(
                                                pc_rect,
                                                2.0,
                                                if pc_active {
                                                    Color32::from_rgba_unmultiplied(
                                                        26, 115, 200, 225,
                                                    )
                                                } else {
                                                    Color32::from_rgba_unmultiplied(
                                                        26, 26, 28, 210,
                                                    )
                                                },
                                            );
                                            p.rect_stroke(
                                                pc_rect,
                                                2.0,
                                                Stroke::new(
                                                    0.8_f32,
                                                    Color32::from_rgba_unmultiplied(
                                                        255, 255, 255, 80,
                                                    ),
                                                ),
                                                egui::StrokeKind::Inside,
                                            );
                                            p.text(
                                                pc_rect.center(),
                                                egui::Align2::CENTER_CENTER,
                                                "...",
                                                egui::FontId::proportional(9.5),
                                                Color32::WHITE,
                                            );
                                            pancrop_pill_rects.push((clip.id, pc_rect));
                                        }
                                    }

                                    // Fade In / Fade Out curves
                                    if clip.fade_in_sec > 0.01 {
                                        let fx = (crect.left()
                                            + clip.fade_in_sec as f32 * self.px_per_sec)
                                            .min(crect.right());
                                        p.line_segment(
                                            [
                                                Pos2::new(crect.left(), crect.bottom()),
                                                Pos2::new(fx, crect.top() + 2.0),
                                            ],
                                            Stroke::new(1.5_f32, Color32::from_rgb(235, 242, 250)),
                                        );
                                    }
                                    if clip.fade_out_sec > 0.01 {
                                        let fx = (crect.right()
                                            - clip.fade_out_sec as f32 * self.px_per_sec)
                                            .max(crect.left());
                                        p.line_segment(
                                            [
                                                Pos2::new(fx, crect.top() + 2.0),
                                                Pos2::new(crect.right(), crect.bottom()),
                                            ],
                                            Stroke::new(1.5_f32, Color32::from_rgb(235, 242, 250)),
                                        );
                                    }

                                    // VEGAS 22 selection outline: Gold (#E8C635) for Video, VEGAS Blue (#2680EB) for Audio
                                    let border_col = if is_sel {
                                        if tr_kind == TrackKind::Video {
                                            VIDEO_CLIP_SEL_GOLD
                                        } else {
                                            VEGAS_BLUE_BRIGHT
                                        }
                                    } else {
                                        Color32::from_rgb(66, 66, 66)
                                    };
                                    p.rect_stroke(
                                        crect,
                                        2.0,
                                        Stroke::new(if is_sel { 2.0_f32 } else { 1.0_f32 }, border_col),
                                        egui::StrokeKind::Inside,
                                    );
                                }
                                drop(audio_cache);

                                // Auto-Crossfade X-curves where clips overlap
                                if self.project.auto_crossfade && clips_snap.len() >= 2 {
                                    let mut s = clips_snap.clone();
                                    s.sort_by(|a, b| a.start_sec.partial_cmp(&b.start_sec).unwrap());
                                    for pair in s.windows(2) {
                                        if pair[0].end_sec() > pair[1].start_sec + 0.02 {
                                            let ox0 = lane_rect.left()
                                                + ((pair[1].start_sec - self.scroll_x_sec) as f32)
                                                    * self.px_per_sec;
                                            let ox1 = lane_rect.left()
                                                + ((pair[0].end_sec() - self.scroll_x_sec) as f32)
                                                    * self.px_per_sec;
                                            let xf = Rect::from_min_max(
                                                Pos2::new(ox0, lane_rect.top() + 3.0),
                                                Pos2::new(ox1, lane_rect.bottom() - 3.0),
                                            );
                                            p.rect_filled(
                                                xf,
                                                0.0,
                                                Color32::from_rgba_unmultiplied(38, 140, 235, 58),
                                            );
                                            let xs = Stroke::new(
                                                1.5_f32,
                                                Color32::from_rgb(98, 206, 255),
                                            );
                                            p.line_segment([xf.left_top(), xf.right_bottom()], xs);
                                            p.line_segment([xf.left_bottom(), xf.right_top()], xs);
                                        }
                                    }
                                }

                                // Right-click hit-test (remember context_clip_id before opening context menu)
                                if lane_resp.secondary_clicked() {
                                    if let Some(pos) = lane_resp.interact_pointer_pos() {
                                        let t_click = self.scroll_x_sec
                                            + ((pos.x - lane_rect.left()) / self.px_per_sec) as f64;
                                        let hit = clips_snap
                                            .iter()
                                            .rev()
                                            .find(|c| t_click >= c.start_sec && t_click <= c.end_sec())
                                            .map(|c| c.id);
                                        self.context_clip_id = hit;
                                        if let Some(cid) = hit {
                                            if !self.is_clip_selected(cid) {
                                                self.select_single_clip(cid);
                                            }
                                        }
                                    }
                                }

                                // Full VEGAS Right-Click Context Menu (Clip or Empty Space)
                                lane_resp.context_menu(|ui| {
                                    if let Some(cid) = self.context_clip_id {
                                        if self.project.find_clip(cid).is_some() {
                                            if menu_item(ui, "Cut", "Ctrl+X") {
                                                self.selected_clip_id = Some(cid);
                                                self.cut_selected_clip();
                                                ui.close_menu();
                                            }
                                            if menu_item(ui, "Copy", "Ctrl+C") {
                                                self.selected_clip_id = Some(cid);
                                                self.copy_selected_clip();
                                                ui.close_menu();
                                            }
                                            if menu_item(ui, "Duplicate", "Ctrl+D") {
                                                self.selected_clip_id = Some(cid);
                                                self.duplicate_selected_clip();
                                                ui.close_menu();
                                            }
                                            if menu_item(ui, "Split at Cursor", "S") {
                                                self.selected_clip_id = Some(cid);
                                                self.split_at_playhead();
                                                ui.close_menu();
                                            }
                                            ui.separator();
                                            if menu_item(ui, "Delete", "Del") {
                                                self.selected_clip_id = Some(cid);
                                                self.delete_selected_clip(false);
                                                ui.close_menu();
                                            }
                                            if menu_item(ui, "Ripple Delete", "Ctrl+Del") {
                                                self.selected_clip_id = Some(cid);
                                                self.delete_selected_clip(true);
                                                ui.close_menu();
                                            }
                                            ui.separator();

                                            let mut switch_changed = false;
                                            ui.menu_button("Switches", |ui| {
                                                if let Some((_, c)) = self.project.find_clip_mut(cid)
                                                {
                                                    if ui.checkbox(&mut c.muted, "Mute Event").changed()
                                                    {
                                                        switch_changed = true;
                                                    }
                                                    if ui
                                                        .checkbox(&mut c.locked, "Lock Event")
                                                        .changed()
                                                    {
                                                        switch_changed = true;
                                                    }
                                                    if ui
                                                        .checkbox(&mut c.reversed, "Reverse")
                                                        .changed()
                                                    {
                                                        switch_changed = true;
                                                    }
                                                    ui.separator();
                                                    for mode in [
                                                        ResampleMode::DisableResample,
                                                        ResampleMode::SmartResample,
                                                        ResampleMode::ForceResample,
                                                        ResampleMode::WeightedBlend,
                                                        ResampleMode::InterpolateBlend,
                                                        ResampleMode::OpticalFlow,
                                                    ] {
                                                        if ui
                                                            .radio_value(
                                                                &mut c.resample,
                                                                mode,
                                                                mode.label(),
                                                            )
                                                            .changed()
                                                        {
                                                            switch_changed = true;
                                                        }
                                                    }
                                                }
                                            });
                                            if switch_changed {
                                                self.push_undo();
                                            }

                                            ui.menu_button("Group", |ui| {
                                                if menu_item(ui, "Remove From Group", "U") {
                                                    self.selected_clip_id = Some(cid);
                                                    self.ungroup_selected();
                                                    ui.close_menu();
                                                }
                                                if menu_item(ui, "Group Selected Clips", "G") {
                                                    self.group_selected_clips();
                                                    ui.close_menu();
                                                }
                                            });
                                            ui.separator();
                                            if ui.button("Video Event FX...").clicked() {
                                                self.select_single_clip(cid);
                                                self.left_tab = LeftDockTab::VideoFx;
                                                ui.close_menu();
                                            }
                                            if ui.button("Video Event Pan / Crop...").clicked() {
                                                self.select_single_clip(cid);
                                                self.left_tab = LeftDockTab::VideoFx;
                                                self.fx_plugin = VideoFxPlugin::PanCrop;
                                                ui.close_menu();
                                            }
                                            return;
                                        }
                                    }

                                    // Empty space context menu
                                    if menu_item(ui, "Paste", "Ctrl+V") {
                                        self.paste_clip_at_playhead();
                                        ui.close_menu();
                                    }
                                    if menu_item(ui, "Insert Marker", "M") {
                                        self.insert_marker_at_playhead();
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                    if menu_item(ui, "Set Loop In", "I") {
                                        self.project.loop_in_sec = self.playhead_sec;
                                        if self.project.loop_out_sec <= self.project.loop_in_sec {
                                            self.project.loop_out_sec =
                                                self.project.timeline_duration();
                                        }
                                        self.push_undo();
                                        ui.close_menu();
                                    }
                                    if menu_item(ui, "Set Loop Out", "O") {
                                        self.project.loop_out_sec = self.playhead_sec;
                                        if self.project.loop_out_sec < self.project.loop_in_sec {
                                            self.project.loop_in_sec = 0.0;
                                        }
                                        self.push_undo();
                                        ui.close_menu();
                                    }
                                    if ui.button("Clear Loop Region").clicked() {
                                        self.clear_loop_region();
                                        ui.close_menu();
                                    }
                                });

                                // Left-click & Drag Interaction on this track lane
                                if lane_resp.clicked() || lane_resp.drag_started() {
                                    if let Some(pos) = lane_resp.interact_pointer_pos() {
                                        // Check `fx` and `...` (Pan/Crop) mini-pills first!
                                        let mut hit_pill = false;
                                        if lane_resp.clicked() {
                                            for (cid, fxr) in &fx_pill_rects {
                                                if fxr.contains(pos) {
                                                    self.select_single_clip(*cid);
                                                    self.left_tab = LeftDockTab::VideoFx;
                                                    hit_pill = true;
                                                    break;
                                                }
                                            }
                                            if !hit_pill {
                                                for (cid, pcr) in &pancrop_pill_rects {
                                                    if pcr.contains(pos) {
                                                        self.select_single_clip(*cid);
                                                        self.left_tab = LeftDockTab::VideoFx;
                                                        self.fx_plugin = VideoFxPlugin::PanCrop;
                                                        hit_pill = true;
                                                        break;
                                                    }
                                                }
                                            }
                                        }

                                        if !hit_pill {
                                            let t_click = self.scroll_x_sec
                                                + ((pos.x - lane_rect.left()) / self.px_per_sec)
                                                    as f64;
                                            let mut hit_clip = None;
                                            for c in clips_snap.iter().rev() {
                                                if t_click >= c.start_sec && t_click <= c.end_sec()
                                                {
                                                    hit_clip = Some(c.clone());
                                                    break;
                                                }
                                            }
                                            let (ctrl_held, alt_held) = ui.input(|i| {
                                                (
                                                    i.modifiers.ctrl || i.modifiers.command,
                                                    i.modifiers.alt,
                                                )
                                            });
                                            if let Some(c) = hit_clip {
                                                if lane_resp.clicked() && ctrl_held {
                                                    if let Some(idx) = self
                                                        .selected_clips
                                                        .iter()
                                                        .position(|&id| id == c.id)
                                                    {
                                                        self.selected_clips.remove(idx);
                                                        if self.selected_clip_id == Some(c.id) {
                                                            self.selected_clip_id =
                                                                self.selected_clips.last().copied();
                                                        }
                                                    } else {
                                                        self.selected_clips.push(c.id);
                                                        self.selected_clip_id = Some(c.id);
                                                    }
                                                } else if !self.is_clip_selected(c.id)
                                                    || lane_resp.clicked()
                                                {
                                                    self.select_single_clip(c.id);
                                                } else {
                                                    self.selected_clip_id = Some(c.id);
                                                }

                                                if lane_resp.drag_started() {
                                                    if c.locked {
                                                        self.set_status("Event is locked", false);
                                                    } else {
                                                        let cx0 = lane_rect.left()
                                                            + ((c.start_sec - self.scroll_x_sec)
                                                                as f32)
                                                                * self.px_per_sec;
                                                        let cx1 = lane_rect.left()
                                                            + ((c.end_sec() - self.scroll_x_sec)
                                                                as f32)
                                                                * self.px_per_sec;
                                                        let near_top =
                                                            pos.y < lane_rect.top() + 18.0;
                                                        let mode = if alt_held {
                                                            ClipDragMode::Envelope
                                                        } else if near_top
                                                            && (pos.x - cx0).abs() < 12.0
                                                        {
                                                            ClipDragMode::FadeIn
                                                        } else if near_top
                                                            && (pos.x - cx1).abs() < 12.0
                                                        {
                                                            ClipDragMode::FadeOut
                                                        } else if (pos.x - cx0).abs() < 9.0 {
                                                            ClipDragMode::TrimLeft
                                                        } else if (pos.x - cx1).abs() < 9.0 {
                                                            if ctrl_held {
                                                                ClipDragMode::TimeStretchRight
                                                            } else {
                                                                ClipDragMode::TrimRight
                                                            }
                                                        } else {
                                                            ClipDragMode::Move
                                                        };

                                                        let mut grouped_orig_starts = Vec::new();
                                                        if let Some(gid) = c.group_id {
                                                            for tr in &self.project.tracks {
                                                                for gc in &tr.clips {
                                                                    if gc.group_id == Some(gid)
                                                                        && !gc.locked
                                                                    {
                                                                        grouped_orig_starts.push((
                                                                            gc.id,
                                                                            gc.start_sec,
                                                                        ));
                                                                    }
                                                                }
                                                            }
                                                        }

                                                        self.drag_clip = Some(ClipDragState {
                                                            clip_id: c.id,
                                                            group_id: c.group_id,
                                                            orig_track_idx: ti,
                                                            track_kind: tr_kind,
                                                            mode,
                                                            start_mouse_x: pos.x,
                                                            start_mouse_y: pos.y,
                                                            orig_start: c.start_sec,
                                                            orig_dur: c.duration_sec,
                                                            orig_src_in: c.source_in_sec,
                                                            orig_speed: c.speed,
                                                            orig_opacity: c.opacity,
                                                            orig_gain_db: c.gain_db,
                                                            clip_rect_top: lane_rect.top() + 2.0,
                                                            clip_rect_bottom: lane_rect.bottom()
                                                                - 2.0,
                                                            grouped_orig_starts,
                                                        });
                                                    }
                                                }
                                            } else {
                                                self.seek_to(t_click.max(0.0));
                                                if lane_resp.drag_started() {
                                                    self.dragging_playhead = true;
                                                }
                                            }
                                        }
                                    }
                                }

                                // Vertical Playhead line
                                let ph_x = lane_rect.left()
                                    + ((self.playhead_sec - self.scroll_x_sec) as f32)
                                        * self.px_per_sec;
                                if ph_x >= lane_rect.left() && ph_x <= lane_rect.right() {
                                    p.line_segment(
                                        [
                                            Pos2::new(ph_x, lane_rect.top()),
                                            Pos2::new(ph_x, lane_rect.bottom()),
                                        ],
                                        Stroke::new(1.4_f32, Color32::from_rgb(42, 182, 255)),
                                    );
                                }

                                // Marker guide lines
                                for m in &self.project.markers {
                                    let mx = lane_rect.left()
                                        + ((m.time_sec - self.scroll_x_sec) as f32)
                                            * self.px_per_sec;
                                    if mx >= lane_rect.left() && mx <= lane_rect.right() {
                                        p.line_segment(
                                            [
                                                Pos2::new(mx, lane_rect.top()),
                                                Pos2::new(mx, lane_rect.bottom()),
                                            ],
                                            Stroke::new(
                                                0.8_f32,
                                                Color32::from_rgba_unmultiplied(235, 145, 40, 80),
                                            ),
                                        );
                                    }
                                }
                            });
                        }

                        // Active Clip Drag Updates (Move + Vertical Track Switch + Trim + TimeStretch + Fade + Envelope)
                        if let Some(ds) = self.drag_clip.clone() {
                            if ui.input(|i| i.pointer.primary_down()) {
                                if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                                    let dx_sec =
                                        ((pos.x - ds.start_mouse_x) / self.px_per_sec) as f64;
                                    match ds.mode {
                                        ClipDragMode::Move => {
                                            let new_start = self.snap_time(
                                                ds.orig_start + dx_sec,
                                                ds.orig_dur,
                                                Some(ds.clip_id),
                                                ds.group_id,
                                            );
                                            let delta = new_start - ds.orig_start;
                                            if ds.group_id.is_some() {
                                                for (gid_cid, g_orig) in &ds.grouped_orig_starts {
                                                    if let Some((_, c)) =
                                                        self.project.find_clip_mut(*gid_cid)
                                                    {
                                                        if !c.locked {
                                                            c.start_sec = (g_orig + delta).max(0.0);
                                                        }
                                                    }
                                                }
                                            } else if let Some((_, c)) =
                                                self.project.find_clip_mut(ds.clip_id)
                                            {
                                                if !c.locked {
                                                    c.start_sec = new_start;
                                                }
                                            }

                                            // Vertical Drag Between Tracks of the SAME TrackKind
                                            if let Some(&(target_ti, target_kind, _)) =
                                                track_lane_rects.iter().find(|(_, _, r)| {
                                                    pos.y >= r.top() && pos.y <= r.bottom()
                                                })
                                            {
                                                if target_kind == ds.track_kind {
                                                    if let Some((cur_ti, c_ref)) =
                                                        self.project.find_clip(ds.clip_id)
                                                    {
                                                        if cur_ti != target_ti && !c_ref.locked {
                                                            if let Some(idx) = self.project.tracks
                                                                [cur_ti]
                                                                .clips
                                                                .iter()
                                                                .position(|c| c.id == ds.clip_id)
                                                            {
                                                                let moved = self.project.tracks
                                                                    [cur_ti]
                                                                    .clips
                                                                    .remove(idx);
                                                                self.project.tracks[target_ti]
                                                                    .clips
                                                                    .push(moved);
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        ClipDragMode::TrimRight => {
                                            if let Some((_, c)) =
                                                self.project.find_clip_mut(ds.clip_id)
                                            {
                                                if !c.locked {
                                                    c.duration_sec =
                                                        (ds.orig_dur + dx_sec).max(0.15);
                                                }
                                            }
                                        }
                                        ClipDragMode::TrimLeft => {
                                            let clamped = dx_sec.clamp(
                                                -ds.orig_src_in / ds.orig_speed,
                                                ds.orig_dur - 0.15,
                                            );
                                            if let Some((_, c)) =
                                                self.project.find_clip_mut(ds.clip_id)
                                            {
                                                if !c.locked {
                                                    c.start_sec =
                                                        (ds.orig_start + clamped).max(0.0);
                                                    c.duration_sec =
                                                        (ds.orig_dur - clamped).max(0.15);
                                                    c.source_in_sec = (ds.orig_src_in
                                                        + clamped * ds.orig_speed)
                                                        .max(0.0);
                                                }
                                            }
                                        }
                                        ClipDragMode::TimeStretchRight => {
                                            let new_dur = (ds.orig_dur + dx_sec).max(0.15);
                                            let new_speed = (ds.orig_speed
                                                * (ds.orig_dur / new_dur))
                                                .clamp(0.15, 6.0);
                                            if let Some((_, c)) =
                                                self.project.find_clip_mut(ds.clip_id)
                                            {
                                                if !c.locked {
                                                    c.duration_sec = new_dur;
                                                    c.speed = new_speed;
                                                }
                                            }
                                            self.set_status(
                                                format!("Time-Stretch Velocity: {new_speed:.2}x"),
                                                false,
                                            );
                                        }
                                        ClipDragMode::FadeIn => {
                                            if let Some((_, c)) =
                                                self.project.find_clip_mut(ds.clip_id)
                                            {
                                                if !c.locked {
                                                    c.fade_in_sec =
                                                        dx_sec.clamp(0.0, c.duration_sec * 0.5);
                                                }
                                            }
                                        }
                                        ClipDragMode::FadeOut => {
                                            if let Some((_, c)) =
                                                self.project.find_clip_mut(ds.clip_id)
                                            {
                                                if !c.locked {
                                                    c.fade_out_sec =
                                                        (-dx_sec).clamp(0.0, c.duration_sec * 0.5);
                                                }
                                            }
                                        }
                                        ClipDragMode::Envelope => {
                                            let dy = ds.start_mouse_y - pos.y;
                                            let span = (ds.clip_rect_bottom - ds.clip_rect_top - 6.0)
                                                .max(24.0);
                                            let delta_norm = dy / span;
                                            let tip_text = if ds.track_kind == TrackKind::Video {
                                                let new_op =
                                                    (ds.orig_opacity + delta_norm).clamp(0.0, 1.0);
                                                if let Some((_, c)) =
                                                    self.project.find_clip_mut(ds.clip_id)
                                                {
                                                    c.opacity = new_op;
                                                }
                                                let msg =
                                                    format!("Opacity: {:.0}%", new_op * 100.0);
                                                self.set_status(msg.clone(), false);
                                                msg
                                            } else {
                                                let new_db = (ds.orig_gain_db + delta_norm * 36.0)
                                                    .clamp(-24.0, 12.0);
                                                if let Some((_, c)) =
                                                    self.project.find_clip_mut(ds.clip_id)
                                                {
                                                    c.gain_db = new_db;
                                                }
                                                let msg = format!("Gain: {new_db:+.1} dB");
                                                self.set_status(msg.clone(), false);
                                                msg
                                            };
                                            let tp = ui.ctx().layer_painter(egui::LayerId::new(
                                                egui::Order::Tooltip,
                                                egui::Id::new("env_drag_tip"),
                                            ));
                                            let tw = tip_text.len() as f32 * 6.2 + 12.0;
                                            let trect = Rect::from_min_size(
                                                pos + Vec2::new(12.0, -22.0),
                                                Vec2::new(tw, 18.0),
                                            );
                                            tp.rect_filled(
                                                trect,
                                                2.5,
                                                Color32::from_rgba_unmultiplied(18, 28, 42, 235),
                                            );
                                            tp.rect_stroke(
                                                trect,
                                                2.5,
                                                Stroke::new(1.0_f32, VEGAS_BLUE_BRIGHT),
                                                egui::StrokeKind::Inside,
                                            );
                                            tp.text(
                                                trect.center(),
                                                egui::Align2::CENTER_CENTER,
                                                tip_text,
                                                egui::FontId::monospace(10.0),
                                                Color32::WHITE,
                                            );
                                        }
                                    }
                                    let _ = ds.orig_track_idx;
                                }
                            } else {
                                self.drag_clip = None;
                                self.push_undo();
                            }
                        }

                        if self.dragging_playhead {
                            if ui.input(|i| i.pointer.primary_down()) {
                                if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                                    let t = self.scroll_x_sec
                                        + ((pos.x - lane_left_origin_x) / self.px_per_sec) as f64;
                                    self.seek_to(t.max(0.0));
                                }
                            } else {
                                self.dragging_playhead = false;
                            }
                        }
                    });
            },
        );

        // === PROJECT MEDIA DRAG-AND-DROP GHOST PREVIEW & DROP ===
        if let Some(aid) = self.dragging_asset_id {
            let primary_down = ui.input(|i| i.pointer.primary_down());
            let ptr = ui.input(|i| i.pointer.interact_pos());
            if let Some(asset) = self.project.find_asset(aid).cloned() {
                let dur = asset.duration_sec.max(0.5);
                let mut dropped_on_lane: Option<(usize, f64)> = None;

                if let Some(pos) = ptr {
                    if let Some(&(ti, _kind, lrect)) =
                        track_lane_rects.iter().find(|(_, _, r)| r.contains(pos))
                    {
                        let raw_t = (self.scroll_x_sec
                            + ((pos.x - lrect.left()) / self.px_per_sec) as f64)
                            .max(0.0);
                        let drop_t = self.snap_time(raw_t, dur, None, None);
                        if primary_down {
                            let gx0 = lrect.left()
                                + ((drop_t - self.scroll_x_sec) as f32) * self.px_per_sec;
                            let gx1 = lrect.left()
                                + ((drop_t + dur - self.scroll_x_sec) as f32) * self.px_per_sec;
                            let ghost_rect = Rect::from_min_max(
                                Pos2::new(gx0.max(lrect.left()), lrect.top() + 2.0),
                                Pos2::new(
                                    gx1.min(lrect.right()).max(gx0.max(lrect.left()) + 16.0),
                                    lrect.bottom() - 2.0,
                                ),
                            );
                            let gp = ui.ctx().layer_painter(egui::LayerId::new(
                                egui::Order::Foreground,
                                egui::Id::new("media_drop_ghost"),
                            ));
                            gp.rect_filled(
                                ghost_rect,
                                2.0,
                                Color32::from_rgba_unmultiplied(38, 128, 235, 92),
                            );
                            gp.rect_stroke(
                                ghost_rect,
                                2.0,
                                Stroke::new(1.8_f32, Color32::from_rgb(106, 196, 255)),
                                egui::StrokeKind::Inside,
                            );
                            gp.text(
                                Pos2::new(ghost_rect.left() + 6.0, ghost_rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                format!("+ {} ({:.2}s)", truncate_label(&asset.name, 26), drop_t),
                                egui::FontId::proportional(10.5),
                                Color32::WHITE,
                            );
                        } else {
                            dropped_on_lane = Some((ti, drop_t));
                        }
                    } else if primary_down {
                        // Floating badge while dragging from Project Media before reaching timeline
                        let gp = ui.ctx().layer_painter(egui::LayerId::new(
                            egui::Order::Tooltip,
                            egui::Id::new("media_drag_badge"),
                        ));
                        let lbl = format!("Drop on track: {}", truncate_label(&asset.name, 26));
                        let bw = lbl.len() as f32 * 5.8 + 14.0;
                        let brect =
                            Rect::from_min_size(pos + Vec2::new(12.0, 10.0), Vec2::new(bw, 20.0));
                        gp.rect_filled(
                            brect,
                            3.0,
                            Color32::from_rgba_unmultiplied(22, 62, 114, 230),
                        );
                        gp.rect_stroke(
                            brect,
                            3.0,
                            Stroke::new(1.0_f32, VEGAS_BLUE_BRIGHT),
                            egui::StrokeKind::Inside,
                        );
                        gp.text(
                            brect.center(),
                            egui::Align2::CENTER_CENTER,
                            lbl,
                            egui::FontId::proportional(10.5),
                            Color32::WHITE,
                        );
                    }
                }

                if let Some((ti, drop_t)) = dropped_on_lane {
                    self.add_asset_to_track_at(aid, ti, drop_t);
                    self.dragging_asset_id = None;
                } else if !primary_down {
                    self.dragging_asset_id = None;
                }
            } else {
                self.dragging_asset_id = None;
            }
        }

        // === INTERACTIVE HORIZONTAL TIMELINE SCROLLBAR (12px right above bottom bar) ===
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let (left_sp, _) =
                ui.allocate_exact_size(Vec2::new(header_w, hscroll_h), egui::Sense::hover());
            ui.painter()
                .rect_filled(left_sp, 0.0, Color32::from_rgb(28, 28, 28));
            ui.painter().rect_stroke(
                left_sp,
                0.0,
                Stroke::new(1.0_f32, BORDER_COL),
                egui::StrokeKind::Inside,
            );

            let (bar_rect, bar_resp) =
                ui.allocate_exact_size(Vec2::new(lane_w, hscroll_h), egui::Sense::click_and_drag());
            let bp = ui.painter();
            bp.rect_filled(bar_rect, 0.0, Color32::from_rgb(22, 22, 22));
            bp.rect_stroke(
                bar_rect,
                0.0,
                Stroke::new(1.0_f32, Color32::from_rgb(44, 44, 44)),
                egui::StrokeKind::Inside,
            );

            let visible_dur = (lane_w / self.px_per_sec.max(1.0)) as f64;
            let content_dur = (self.project.timeline_duration() + 8.0)
                .max(self.scroll_x_sec + visible_dur)
                .max(visible_dur);
            let max_scroll = (content_dur - visible_dur).max(0.0);
            let thumb_frac = (visible_dur / content_dur).clamp(0.06, 1.0) as f32;
            let track_w = (bar_rect.width() - 4.0).max(20.0);
            let thumb_w = (track_w * thumb_frac).max(26.0).min(track_w);
            let travel = (track_w - thumb_w).max(0.0);
            let scroll_frac = if max_scroll > 0.001 {
                (self.scroll_x_sec / max_scroll).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            let thumb_x0 = bar_rect.left() + 2.0 + travel * scroll_frac;
            let thumb_rect = Rect::from_min_size(
                Pos2::new(thumb_x0, bar_rect.top() + 2.0),
                Vec2::new(thumb_w, (hscroll_h - 4.0).max(4.0)),
            );
            let thumb_col = if bar_resp.dragged() {
                VEGAS_BLUE_BRIGHT
            } else if bar_resp.hovered() {
                Color32::from_rgb(104, 104, 108)
            } else {
                Color32::from_rgb(76, 76, 80)
            };
            bp.rect_filled(thumb_rect, 2.0, thumb_col);

            if (bar_resp.clicked() || bar_resp.dragged()) && max_scroll > 0.001 && travel > 1.0 {
                if let Some(pos) = bar_resp.interact_pointer_pos() {
                    let frac = ((pos.x - bar_rect.left() - 2.0 - thumb_w * 0.5) / travel)
                        .clamp(0.0, 1.0) as f64;
                    self.scroll_x_sec = (frac * max_scroll).max(0.0);
                }
            }
        });

        if let Some(action) = pending_track_action {
            self.apply_track_action(action);
        }
    }

    /// Bottom 28px VEGAS Timeline Bar: Left Master Bus + Mute + Meter + dB + Rate | Right Transport + Edit Tools + H/V Zoom
    fn ui_timeline_bottom_bar(&mut self, ui: &mut egui::Ui) {
        let header_w = TIMELINE_HEADER_W;
        let bottom_bar_h = 28.0_f32;
        let full_w = ui.available_width();
        let lane_w = (full_w - header_w).max(200.0);

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;

            // Left (TIMELINE_HEADER_W): Master Bus + M (Mute) + stereo meter + live dB + Vol + Rate
            egui::Frame::NONE
                .fill(Color32::from_rgb(33, 33, 33))
                .stroke(Stroke::new(1.0_f32, BORDER_COL))
                .inner_margin(egui::Margin::symmetric(5, 2))
                .show(ui, |ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(header_w - 10.0, bottom_bar_h - 4.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 3.0;
                            ui.label(
                                egui::RichText::new("Master")
                                    .size(10.0)
                                    .strong()
                                    .color(Color32::from_rgb(205, 205, 205)),
                            );
                            let m_btn = egui::Button::new(
                                egui::RichText::new("M")
                                    .size(9.5)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .min_size(Vec2::new(17.0, 17.0))
                            .fill(if self.master_muted {
                                Color32::from_rgb(190, 52, 52)
                            } else {
                                Color32::from_rgb(54, 54, 54)
                            });
                            if ui.add(m_btn).on_hover_text("Mute Master Bus").clicked() {
                                self.toggle_master_mute();
                            }

                            let pk_l = if self.master_muted {
                                0.0
                            } else {
                                self.audio.current_peak_l
                            };
                            let pk_r = if self.master_muted {
                                0.0
                            } else {
                                self.audio.current_peak_r
                            };
                            let (mrect, _) = ui.allocate_exact_size(
                                Vec2::new(38.0, 12.0),
                                egui::Sense::hover(),
                            );
                            paint_horizontal_stereo_vu(ui.painter(), mrect, pk_l, pk_r);

                            let pk_max = pk_l.max(pk_r);
                            let db_str = format_peak_db(pk_max);
                            ui.label(
                                egui::RichText::new(db_str)
                                    .monospace()
                                    .size(9.0)
                                    .color(if pk_max > 0.85 {
                                        Color32::from_rgb(245, 92, 92)
                                    } else if pk_max > 0.01 {
                                        Color32::from_rgb(142, 224, 156)
                                    } else {
                                        Color32::from_rgb(140, 140, 140)
                                    }),
                            );

                            if ui
                                .add(
                                    egui::DragValue::new(&mut self.project.master_volume)
                                        .speed(0.02)
                                        .range(0.0..=2.0)
                                        .fixed_decimals(2)
                                        .prefix("V "),
                                )
                                .changed()
                            {
                                self.master_muted = self.project.master_volume <= 0.001;
                                if !self.master_muted {
                                    self.master_prev_vol = self.project.master_volume;
                                }
                            }
                            let mut rate = self.shuttle_rate.clamp(0.25, 2.0);
                            if ui
                                .add(
                                    egui::DragValue::new(&mut rate)
                                        .speed(0.02)
                                        .range(0.25..=2.0)
                                        .fixed_decimals(2)
                                        .prefix("R "),
                                )
                                .changed()
                            {
                                self.shuttle_rate = rate;
                            }
                        },
                    );
                });

            // Right (lane_w): Transport | Edit Tools | H-Zoom & V-Height Zoom
            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(6, 2))
                .show(ui, |ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new((lane_w - 12.0).max(120.0), bottom_bar_h - 4.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 3.0;

                            // Transport icons
                            icon_toggle_sm(
                                ui,
                                &mut self.project.loop_enabled,
                                VegasIcon::Loop,
                                "Loop Playback (Q)",
                            );
                            if icon_button_sm(ui, VegasIcon::GoStart, "Go to Start (Home)")
                                .clicked()
                            {
                                self.seek_to(0.0);
                            }
                            let p_ico = if self.is_playing {
                                VegasIcon::Pause
                            } else {
                                VegasIcon::Play
                            };
                            if icon_button_sm(ui, p_ico, "Play / Pause (Space / Enter)").clicked()
                            {
                                self.toggle_play();
                            }
                            if icon_button_sm(ui, VegasIcon::Stop, "Stop (K)").clicked() {
                                self.stop_playback();
                            }
                            if icon_button_sm(ui, VegasIcon::PrevFrame, "Previous Frame (Left)")
                                .clicked()
                            {
                                self.seek_to(
                                    (self.playhead_sec - 1.0 / self.project.fps.max(1.0)).max(0.0),
                                );
                            }
                            if icon_button_sm(ui, VegasIcon::NextFrame, "Next Frame (Right)")
                                .clicked()
                            {
                                self.seek_to(self.playhead_sec + 1.0 / self.project.fps.max(1.0));
                            }
                            if icon_button_sm(ui, VegasIcon::GoEnd, "Go to End (End)").clicked() {
                                let d = self.project.timeline_duration();
                                self.seek_to(d);
                            }

                            ui.separator();

                            // Edit tools
                            if icon_button_sm(ui, VegasIcon::Split, "Split Event (S)").clicked() {
                                self.split_at_playhead();
                            }
                            if icon_button_sm(ui, VegasIcon::Trash, "Delete Event (Del)").clicked()
                            {
                                self.delete_selected_clip(self.project.auto_ripple);
                            }
                            if icon_button_sm(ui, VegasIcon::Group, "Group Selected Clips (G)")
                                .clicked()
                            {
                                self.group_selected_clips();
                            }
                            if icon_button_sm(ui, VegasIcon::Ungroup, "Ungroup (U)").clicked() {
                                self.ungroup_selected();
                            }
                            icon_toggle_sm(
                                ui,
                                &mut self.project.snapping,
                                VegasIcon::Magnet,
                                "Enable Snapping (F8)",
                            );
                            icon_toggle_sm(
                                ui,
                                &mut self.project.auto_crossfade,
                                VegasIcon::Crossfade,
                                "Automatic Crossfades (Ctrl+Shift+X)",
                            );
                            icon_toggle_sm(
                                ui,
                                &mut self.project.auto_ripple,
                                VegasIcon::Ripple,
                                "Auto-Ripple (Ctrl+L)",
                            );
                            if icon_button_sm(ui, VegasIcon::Marker, "Insert Marker (M)").clicked()
                            {
                                self.insert_marker_at_playhead();
                            }
                            if icon_button_sm(
                                ui,
                                VegasIcon::VideoTrack,
                                "Insert Video Track (Ctrl+Shift+Q)",
                            )
                            .clicked()
                            {
                                self.insert_video_track();
                            }
                            if icon_button_sm(
                                ui,
                                VegasIcon::AudioTrack,
                                "Insert Audio Track (Ctrl+Q)",
                            )
                            .clicked()
                            {
                                self.insert_audio_track();
                            }

                            // Right-aligned Zoom controls (Vertical Track Height + Horizontal Timeline Zoom)
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    // Vertical Track Height Zoom (+ / -)
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                egui::RichText::new("+").size(10.5).strong(),
                                            )
                                            .min_size(Vec2::new(19.0, 18.0)),
                                        )
                                        .on_hover_text("Increase Track Height (52..140px)")
                                        .clicked()
                                    {
                                        self.scale_track_heights(12.0);
                                    }
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                egui::RichText::new("-").size(10.5).strong(),
                                            )
                                            .min_size(Vec2::new(19.0, 18.0)),
                                        )
                                        .on_hover_text("Decrease Track Height (52..140px)")
                                        .clicked()
                                    {
                                        self.scale_track_heights(-12.0);
                                    }
                                    ui.label(
                                        egui::RichText::new("H")
                                            .size(9.5)
                                            .color(Color32::from_rgb(140, 140, 140)),
                                    );
                                    ui.separator();

                                    // Horizontal Timeline Zoom
                                    if icon_button_sm(ui, VegasIcon::ZoomIn, "Zoom In (Up)")
                                        .clicked()
                                    {
                                        self.px_per_sec =
                                            (self.px_per_sec * 1.25).clamp(8.0, 400.0);
                                    }
                                    ui.spacing_mut().slider_width = 76.0;
                                    ui.add(
                                        egui::Slider::new(&mut self.px_per_sec, 8.0..=400.0)
                                            .logarithmic(true)
                                            .show_value(false),
                                    );
                                    if icon_button_sm(ui, VegasIcon::ZoomOut, "Zoom Out (Down)")
                                        .clicked()
                                    {
                                        self.px_per_sec =
                                            (self.px_per_sec / 1.25).clamp(8.0, 400.0);
                                    }
                                },
                            );
                        },
                    );
                });
        });
    }

    // =========================================================================
    // VEGAS 22 TABBED PROJECT PROPERTIES MODAL (Alt+Enter / Gear Icon / File -> Properties)
    // =========================================================================
    fn ui_project_properties_modal(&mut self, ctx: &egui::Context) {
        let mut open = self.show_props_modal;
        let mut apply_to_all = false;
        let mut open_notes_tab = false;

        egui::Window::new("Project Properties")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(490.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;

                // VEGAS 22 Modal Tab Strip: Video | Audio | Summary
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for (tab, lbl) in [
                        (PropsTab::Video, "Video"),
                        (PropsTab::Audio, "Audio"),
                        (PropsTab::Summary, "Summary"),
                    ] {
                        let active = self.props_tab == tab;
                        let btn = egui::Button::new(
                            egui::RichText::new(lbl).size(11.5).strong().color(if active {
                                Color32::WHITE
                            } else {
                                Color32::from_rgb(185, 185, 185)
                            }),
                        )
                        .min_size(Vec2::new(76.0, 24.0))
                        .fill(if active {
                            VEGAS_BLUE
                        } else {
                            Color32::from_rgb(44, 44, 44)
                        });
                        if ui.add(btn).clicked() {
                            self.props_tab = tab;
                        }
                    }
                });
                ui.separator();

                match self.props_tab {
                    PropsTab::Video => {
                        ui.label(egui::RichText::new("Templates").strong().size(11.5));
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .button("YouTube 4K 2160p @ 60fps (RTX NVENC)")
                                .clicked()
                            {
                                self.project.width = 3840;
                                self.project.height = 2160;
                                self.project.fps = 60.0;
                                self.project.render.width = 3840;
                                self.project.render.height = 2160;
                                self.project.render.fps = 60;
                                self.project.render.bitrate_mbps = 68;
                                self.project.render.encoder = RenderEncoder::NvencH264;
                            }
                            if ui.button("YouTube 1440p @ 60fps").clicked() {
                                self.project.width = 2560;
                                self.project.height = 1440;
                                self.project.fps = 60.0;
                                self.project.render.width = 2560;
                                self.project.render.height = 1440;
                                self.project.render.fps = 60;
                                self.project.render.bitrate_mbps = 45;
                                self.project.render.encoder = RenderEncoder::NvencH264;
                            }
                            if ui.button("YouTube 1080p @ 60fps").clicked() {
                                self.project.width = 1920;
                                self.project.height = 1080;
                                self.project.fps = 60.0;
                                self.project.render.width = 1920;
                                self.project.render.height = 1080;
                                self.project.render.fps = 60;
                                self.project.render.bitrate_mbps = 28;
                                self.project.render.encoder = RenderEncoder::NvencH264;
                            }
                        });

                        ui.separator();

                        egui::Grid::new("proj_props_grid")
                            .spacing([12.0, 7.0])
                            .show(ui, |ui| {
                                ui.label("Width:");
                                ui.horizontal(|ui| {
                                    ui.add(
                                        egui::DragValue::new(&mut self.project.width)
                                            .range(320..=3840),
                                    );
                                    ui.label("Height:");
                                    ui.add(
                                        egui::DragValue::new(&mut self.project.height)
                                            .range(180..=2160),
                                    );
                                });
                                ui.end_row();

                                ui.label("Frame rate:");
                                ui.horizontal(|ui| {
                                    ui.add(
                                        egui::DragValue::new(&mut self.project.fps)
                                            .range(23.976..=240.0)
                                            .speed(0.5)
                                            .fixed_decimals(3),
                                    );
                                    if ui.small_button("60.0").clicked() {
                                        self.project.fps = 60.0;
                                    }
                                    if ui.small_button("240.0").clicked() {
                                        self.project.fps = 240.0;
                                    }
                                });
                                ui.end_row();

                                ui.label("Motion blur type:");
                                egui::ComboBox::from_id_salt("proj_blur_curve")
                                    .selected_text(match self.project.default_blend_curve {
                                        BlendWeightCurve::Gaussian => "Gaussian (Smoothie)",
                                        BlendWeightCurve::Equal => "Equal (360° Shutter)",
                                        BlendWeightCurve::Pyramid => "Pyramid",
                                        BlendWeightCurve::Ascending => "Ascending",
                                        BlendWeightCurve::Descending => "Descending",
                                    })
                                    .width(230.0)
                                    .show_ui(ui, |ui| {
                                        for (c, lbl) in [
                                            (BlendWeightCurve::Gaussian, "Gaussian (Smoothie)"),
                                            (BlendWeightCurve::Equal, "Equal (360° Shutter)"),
                                            (BlendWeightCurve::Pyramid, "Pyramid"),
                                            (BlendWeightCurve::Ascending, "Ascending"),
                                            (BlendWeightCurve::Descending, "Descending"),
                                        ] {
                                            ui.selectable_value(
                                                &mut self.project.default_blend_curve,
                                                c,
                                                lbl,
                                            );
                                        }
                                    });
                                ui.end_row();

                                ui.label("Resample mode:");
                                egui::ComboBox::from_id_salt("proj_resample_mode")
                                    .selected_text(self.project.default_resample.label())
                                    .width(230.0)
                                    .show_ui(ui, |ui| {
                                        for m in [
                                            ResampleMode::WeightedBlend,
                                            ResampleMode::InterpolateBlend,
                                            ResampleMode::OpticalFlow,
                                            ResampleMode::SmartResample,
                                            ResampleMode::ForceResample,
                                            ResampleMode::DisableResample,
                                        ] {
                                            ui.selectable_value(
                                                &mut self.project.default_resample,
                                                m,
                                                m.label(),
                                            );
                                        }
                                    });
                                ui.end_row();
                            });

                        ui.separator();

                        ui.horizontal(|ui| {
                            let btn = egui::Button::new(
                                egui::RichText::new(
                                    "Apply Resample & Motion Blur to All Timeline Clips",
                                )
                                .strong()
                                .color(Color32::WHITE),
                            )
                            .fill(VEGAS_BLUE);
                            if ui.add(btn).clicked() {
                                apply_to_all = true;
                            }
                        });
                    }
                    PropsTab::Audio => {
                        let audio_tracks = self
                            .project
                            .tracks
                            .iter()
                            .filter(|t| t.kind == TrackKind::Audio)
                            .count();
                        let audio_clips: usize = self
                            .project
                            .tracks
                            .iter()
                            .filter(|t| t.kind == TrackKind::Audio)
                            .map(|t| t.clips.len())
                            .sum();

                        egui::Grid::new("proj_props_audio_grid")
                            .spacing([14.0, 8.0])
                            .show(ui, |ui| {
                                ui.label("Master Bus Mode:");
                                ui.label("Stereo (44,100 Hz / 48,000 Hz, 16-bit PCM)");
                                ui.end_row();

                                ui.label("Master Volume:");
                                ui.horizontal(|ui| {
                                    if ui
                                        .add(
                                            egui::Slider::new(
                                                &mut self.project.master_volume,
                                                0.0..=2.0,
                                            )
                                            .fixed_decimals(2),
                                        )
                                        .changed()
                                    {
                                        self.master_muted = self.project.master_volume <= 0.001;
                                        if !self.master_muted {
                                            self.master_prev_vol = self.project.master_volume;
                                        }
                                    }
                                    if ui
                                        .button(if self.master_muted { "Unmute" } else { "Mute" })
                                        .clicked()
                                    {
                                        self.toggle_master_mute();
                                    }
                                });
                                ui.end_row();

                                ui.label("Render Audio Bitrate:");
                                ui.add(
                                    egui::Slider::new(
                                        &mut self.project.render.audio_kbps,
                                        128..=384,
                                    )
                                    .suffix(" kbps"),
                                );
                                ui.end_row();

                                ui.label("Active Audio Tracks:");
                                ui.label(format!("{audio_tracks} track(s), {audio_clips} event(s)"));
                                ui.end_row();
                            });
                    }
                    PropsTab::Summary => {
                        let total_tracks = self.project.tracks.len();
                        let video_tracks = self
                            .project
                            .tracks
                            .iter()
                            .filter(|t| t.kind == TrackKind::Video)
                            .count();
                        let audio_tracks = total_tracks.saturating_sub(video_tracks);
                        let total_clips: usize =
                            self.project.tracks.iter().map(|t| t.clips.len()).sum();
                        let total_assets = self.project.assets.len();
                        let total_markers = self.project.markers.len();
                        let dur = self.project.timeline_duration();
                        let tc = format_timecode(dur, self.project.fps);
                        let path_str = self
                            .project_path
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| "(Unsaved project)".to_string());

                        egui::Grid::new("proj_props_summary_grid")
                            .striped(true)
                            .spacing([16.0, 6.0])
                            .show(ui, |ui| {
                                ui.label("Project Name:");
                                ui.label(egui::RichText::new(&self.project.name).strong());
                                ui.end_row();

                                ui.label("File Location:");
                                ui.label(truncate_label(&path_str, 46));
                                ui.end_row();

                                ui.label("Format:");
                                ui.label(format!(
                                    "{}x{}x32 @ {:.3} fps",
                                    self.project.width, self.project.height, self.project.fps
                                ));
                                ui.end_row();

                                ui.label("Timeline Duration:");
                                ui.label(format!("{tc} ({dur:.2}s)"));
                                ui.end_row();

                                ui.label("Total Tracks:");
                                ui.label(format!(
                                    "{total_tracks} ({video_tracks} Video, {audio_tracks} Audio)"
                                ));
                                ui.end_row();

                                ui.label("Total Timeline Events:");
                                ui.label(format!("{total_clips} clip(s)"));
                                ui.end_row();

                                ui.label("Project Media Assets:");
                                ui.label(format!("{total_assets} file(s)"));
                                ui.end_row();

                                ui.label("Markers:");
                                ui.label(format!("{total_markers} marker(s)"));
                                ui.end_row();
                            });

                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("Project Notes:").strong());
                            if ui.small_button("Open Project Notes Tab").clicked() {
                                open_notes_tab = true;
                            }
                        });
                        ui.add(
                            egui::TextEdit::multiline(&mut self.project.project_notes)
                                .desired_rows(3)
                                .desired_width(f32::INFINITY)
                                .hint_text("Optional project notes..."),
                        );
                    }
                }
            });

        self.show_props_modal = open;
        if open_notes_tab {
            self.left_tab = LeftDockTab::ProjectNotes;
            self.show_props_modal = false;
        }

        if apply_to_all {
            let def_rs = self.project.default_resample;
            let def_curve = self.project.default_blend_curve;
            let mut count = 0usize;
            for tr in &mut self.project.tracks {
                if tr.kind == TrackKind::Video {
                    for c in &mut tr.clips {
                        if c.asset_id.is_some() {
                            c.resample = def_rs;
                            c.blend_curve = def_curve;
                            count += 1;
                        }
                    }
                }
            }
            self.push_undo();
            self.set_status(
                format!("Applied {} & {} to {count} clip(s)", def_rs.label(), def_curve.label()),
                false,
            );
        }
    }

    // =========================================================================
    // VEGAS PRO "RENDER AS..." MODAL (Ctrl+M)
    // =========================================================================
    fn ui_render_as_modal(&mut self, ctx: &egui::Context) {
        let mut open = self.show_render_modal;
        let mut trigger_render = false;
        let mut trigger_cancel = false;

        egui::Window::new("Render As...")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(540.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                egui::Frame::NONE
                    .fill(Color32::from_rgb(24, 92, 48))
                    .corner_radius(3.0)
                    .inner_margin(egui::Margin::symmetric(8, 4))
                    .show(ui, |ui| {
                        ui.label(
                            egui::RichText::new(
                                "Engine: Built-In OpenSVP OpenCL GPU Interp + AVX2 SIMD Blend + RTX CUDA 4K NVENC",
                            )
                            .size(11.0)
                            .strong()
                            .color(Color32::from_rgb(148, 252, 186)),
                        );
                    });
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new("YouTube Templates (RTX NVENC + 60fps Frame Blending)")
                        .strong(),
                );
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .button("YouTube 4K 60fps (RTX H.264)")
                        .on_hover_text("3840x2160 @ 60fps, 68 Mbps, RTX NVENC HQ")
                        .clicked()
                    {
                        self.project.render.width = 3840;
                        self.project.render.height = 2160;
                        self.project.render.fps = 60;
                        self.project.render.bitrate_mbps = 68;
                        self.project.render.encoder = RenderEncoder::NvencH264;
                    }
                    if ui
                        .button("YouTube 4K 60fps (RTX HEVC)")
                        .on_hover_text("3840x2160 @ 60fps, 55 Mbps, RTX HEVC HQ")
                        .clicked()
                    {
                        self.project.render.width = 3840;
                        self.project.render.height = 2160;
                        self.project.render.fps = 60;
                        self.project.render.bitrate_mbps = 55;
                        self.project.render.encoder = RenderEncoder::NvencHevc;
                    }
                    if ui
                        .button("YouTube 1440p 60fps")
                        .on_hover_text("2560x1440 @ 60fps, 45 Mbps, RTX NVENC HQ")
                        .clicked()
                    {
                        self.project.render.width = 2560;
                        self.project.render.height = 1440;
                        self.project.render.fps = 60;
                        self.project.render.bitrate_mbps = 45;
                        self.project.render.encoder = RenderEncoder::NvencH264;
                    }
                    if ui.button("YouTube 1080p 60fps").clicked() {
                        self.project.render.width = 1920;
                        self.project.render.height = 1080;
                        self.project.render.fps = 60;
                        self.project.render.bitrate_mbps = 28;
                        self.project.render.encoder = RenderEncoder::NvencH264;
                    }
                });

                ui.separator();

                ui.horizontal(|ui| {
                    ui.label("Output File:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.project.render.output_path)
                            .desired_width(350.0)
                            .hint_text("C:\\Videos\\my_video.mp4"),
                    );
                    if ui.button("Browse...").clicked() {
                        if let Some(p) = rfd::FileDialog::new()
                            .add_filter("MP4 Video", &["mp4"])
                            .set_file_name("regas_render.mp4")
                            .save_file()
                        {
                            self.project.render.output_path = p.to_string_lossy().to_string();
                        }
                    }
                });

                ui.add_space(4.0);
                egui::Grid::new("render_grid")
                    .spacing([10.0, 6.0])
                    .show(ui, |ui| {
                        ui.label("Encoder:");
                        egui::ComboBox::from_id_salt("ren_enc")
                            .selected_text(self.project.render.encoder.label())
                            .width(290.0)
                            .show_ui(ui, |ui| {
                                for enc in [
                                    RenderEncoder::NvencH264,
                                    RenderEncoder::NvencHevc,
                                    RenderEncoder::X264Software,
                                ] {
                                    ui.selectable_value(
                                        &mut self.project.render.encoder,
                                        enc,
                                        enc.label(),
                                    );
                                }
                            });
                        ui.end_row();

                        ui.label("Resolution:");
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::DragValue::new(&mut self.project.render.width)
                                    .range(320..=3840),
                            );
                            ui.label("x");
                            ui.add(
                                egui::DragValue::new(&mut self.project.render.height)
                                    .range(180..=2160),
                            );
                            ui.label("FPS:");
                            ui.add(
                                egui::DragValue::new(&mut self.project.render.fps).range(24..=240),
                            );
                        });
                        ui.end_row();

                        ui.label("Video Bitrate:");
                        ui.add(
                            egui::Slider::new(&mut self.project.render.bitrate_mbps, 6..=120)
                                .suffix(" Mbps"),
                        );
                        ui.end_row();

                        ui.label("Audio Bitrate:");
                        ui.add(
                            egui::Slider::new(&mut self.project.render.audio_kbps, 128..=384)
                                .suffix(" kbps"),
                        );
                        ui.end_row();
                    });

                ui.checkbox(
                    &mut self.project.render.render_loop_only,
                    "Render Loop Region Only",
                );

                ui.separator();

                let mut is_rendering = false;
                if let Some(ref job) = self.render_job {
                    let st = job.status.lock().unwrap().clone();
                    is_rendering = st.active;
                    ui.add(
                        egui::ProgressBar::new(st.progress)
                            .show_percentage()
                            .animate(st.active),
                    );
                    let info = if st.active {
                        format!(
                            "{}  |  {:.1}s / {:.1}s  |  Speed: {}",
                            st.message, st.current_time_sec, st.total_sec, st.speed_str
                        )
                    } else {
                        st.message.clone()
                    };
                    let col = if st.failed_err.is_some() {
                        Color32::from_rgb(255, 110, 110)
                    } else if st.finished_ok {
                        Color32::from_rgb(90, 225, 130)
                    } else {
                        Color32::from_rgb(190, 196, 204)
                    };
                    ui.label(egui::RichText::new(info).size(11.5).color(col));
                }

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if !is_rendering {
                        let btn = egui::Button::new(
                            egui::RichText::new("Render Video")
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(VEGAS_BLUE);
                        if ui.add(btn).clicked() {
                            trigger_render = true;
                        }
                    } else if ui.button("Cancel Render").clicked() {
                        trigger_cancel = true;
                    }
                });
            });

        self.show_render_modal = open;

        if trigger_cancel {
            if let Some(ref job) = self.render_job {
                job.cancel();
            }
        }
        if trigger_render {
            if self.project.render.output_path.trim().is_empty() {
                if let Some(p) = rfd::FileDialog::new()
                    .add_filter("MP4 Video", &["mp4"])
                    .set_file_name("regas_render.mp4")
                    .save_file()
                {
                    self.project.render.output_path = p.to_string_lossy().to_string();
                }
            }
            if !self.project.render.output_path.trim().is_empty() {
                self.stop_playback();
                match start_render_job(&self.bins, self.project.clone()) {
                    Ok(job) => {
                        self.render_job = Some(job);
                        self.set_status("Rendering video...", false);
                    }
                    Err(e) => self.set_status(e, true),
                }
            }
        }
    }

    // =========================================================================
    // AUTHENTIC VEGAS PRO KEYBOARD SHORTCUTS MODAL
    // =========================================================================
    fn ui_shortcuts_modal(&mut self, ctx: &egui::Context) {
        let mut open = self.show_shortcuts_modal;
        egui::Window::new("VEGAS Pro Shortcuts in Regas")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                let list = [
                    ("S", "Split Event at Playhead"),
                    ("Space", "Play / Stop"),
                    ("Enter", "Play / Pause in Place"),
                    ("J / K / L", "Reverse / Stop / Fast-Forward Shuttle"),
                    ("I / O", "Set Loop Region In / Out Points"),
                    ("Q", "Toggle Loop Playback"),
                    ("F8", "Toggle Snapping"),
                    ("Ctrl+Shift+X", "Toggle Automatic Crossfades"),
                    ("Ctrl+L", "Toggle Auto-Ripple"),
                    ("U", "Ungroup Selected Linked A/V Events"),
                    ("G", "Group Multi-Selected Events"),
                    ("Ctrl+Click / Ctrl+A", "Multi-Select Clips / Select All Events"),
                    ("M", "Insert Timeline Marker"),
                    ("1 .. 9", "Jump Directly to Marker 1..9"),
                    ("Del / Ctrl+Del", "Delete / Ripple Delete Event(s)"),
                    ("Ctrl+C / X / V", "Copy / Cut / Paste Event at Playhead"),
                    ("Ctrl+D", "Duplicate Selected Event"),
                    ("Ctrl+Z / Ctrl+Y", "Undo / Redo (also Ctrl+Shift+Z)"),
                    ("Ctrl+Shift+Q / Ctrl+Q", "Insert Video / Audio Track"),
                    ("Alt+Enter", "Project Properties (Video / Audio / Summary)"),
                    ("Ctrl+M", "Render As... (MP4 + RTX NVENC + Frame Blend)"),
                    ("Ctrl+S / Ctrl+Shift+S", "Save / Save As (.regas)"),
                    ("Ctrl+O / Ctrl+Shift+O", "Open Project / Import Media"),
                    ("Left / Right (or Alt+)", "Step Previous / Next Frame"),
                    ("Ctrl+Left / Right", "Jump 1 Second Back / Forward"),
                    ("Home / W / End", "Go to Timeline Start / End"),
                    ("Up / Down / Wheel", "Zoom Timeline In / Out"),
                    ("Ctrl+Shift+Up / Down", "Fit Full Timeline / Reset Zoom"),
                    ("PageUp / PageDown", "Scroll Timeline Left / Right"),
                    ("Shift+B", "Toggle Bypass Video FX"),
                    ("Ctrl + Drag Clip Edge", "VEGAS Time-Stretch (Velocity / Slow-Mo)"),
                    ("Alt + Drag Inside Clip", "Adjust Video Opacity / Audio Volume Envelope"),
                    ("Shift + Drag Ruler", "Draw Blue Loop Region Selection"),
                    ("Right-Click", "VEGAS Context Menu (Clip / Track / Ruler / Media)"),
                    ("Escape", "Close Modals / Release Input Focus"),
                ];
                egui::ScrollArea::vertical()
                    .max_height(430.0)
                    .show(ui, |ui| {
                        egui::Grid::new("regas_sc")
                            .striped(true)
                            .spacing([18.0, 4.0])
                            .show(ui, |ui| {
                                for (k, d) in list {
                                    ui.label(
                                        egui::RichText::new(k)
                                            .monospace()
                                            .strong()
                                            .color(Color32::from_rgb(104, 196, 255)),
                                    );
                                    ui.label(d);
                                    ui.end_row();
                                }
                            });
                    });
            });
        self.show_shortcuts_modal = open;
    }
}

// =========================================================================
// UI HELPERS (Pure Neutral VEGAS Pro 22.0 Styling)
// =========================================================================

fn menu_item(ui: &mut egui::Ui, label: &str, shortcut: &str) -> bool {
    ui.add(egui::Button::new(label).shortcut_text(shortcut))
        .clicked()
}

fn paint_bottom_tab(ui: &mut egui::Ui, label: &str, active: bool, height: f32) -> egui::Response {
    let w = (label.len() as f32 * 6.5 + 18.0).max(66.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, height), egui::Sense::click());
    let p = ui.painter();

    let bg = if active {
        BG_DOCK
    } else if resp.hovered() {
        Color32::from_rgb(42, 42, 42)
    } else {
        Color32::from_rgb(26, 26, 26)
    };
    p.rect_filled(rect, 0.0, bg);

    // Subtle right divider
    p.line_segment(
        [rect.right_top(), rect.right_bottom()],
        Stroke::new(1.0_f32, Color32::from_rgb(44, 44, 44)),
    );

    // VEGAS blue active bottom accent line
    if active {
        p.rect_filled(
            Rect::from_min_max(
                Pos2::new(rect.left(), rect.bottom() - 2.5),
                rect.max,
            ),
            0.0,
            VEGAS_BLUE_BRIGHT,
        );
    }

    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(11.0),
        if active {
            Color32::WHITE
        } else {
            Color32::from_rgb(174, 174, 174)
        },
    );
    resp
}

fn sidebar_row(ui: &mut egui::Ui, label: &str, active: bool) -> egui::Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 21.0), egui::Sense::click());
    let p = ui.painter();
    let bg = if active {
        VEGAS_BLUE
    } else if resp.hovered() {
        Color32::from_rgb(46, 46, 46)
    } else {
        Color32::TRANSPARENT
    };
    if bg != Color32::TRANSPARENT {
        p.rect_filled(rect, 2.0, bg);
    }
    p.text(
        Pos2::new(rect.left() + 6.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(11.0),
        if active {
            Color32::WHITE
        } else {
            Color32::from_rgb(202, 202, 202)
        },
    );
    resp
}

fn sidebar_fx_row(ui: &mut egui::Ui, label: &str, active: bool, is_fav: bool) -> (bool, bool) {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 21.0), egui::Sense::click());
    let star_rect = Rect::from_min_max(
        Pos2::new(rect.right() - 20.0, rect.top() + 1.0),
        Pos2::new(rect.right() - 2.0, rect.bottom() - 1.0),
    );
    let hover_star = resp
        .hover_pos()
        .is_some_and(|p| star_rect.contains(p));
    let p = ui.painter();
    let bg = if active {
        VEGAS_BLUE
    } else if resp.hovered() {
        Color32::from_rgb(46, 46, 46)
    } else {
        Color32::TRANSPARENT
    };
    if bg != Color32::TRANSPARENT {
        p.rect_filled(rect, 2.0, bg);
    }
    p.text(
        Pos2::new(rect.left() + 6.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(11.0),
        if active {
            Color32::WHITE
        } else {
            Color32::from_rgb(202, 202, 202)
        },
    );

    // Crisp vector 5-point star favorite toggle
    let sc = star_rect.center();
    let r_out = 5.2_f32;
    let r_in = 2.2_f32;
    let mut pts = Vec::with_capacity(10);
    for i in 0..10 {
        let ang = -std::f32::consts::FRAC_PI_2 + i as f32 * (std::f32::consts::PI / 5.0);
        let rad = if i % 2 == 0 { r_out } else { r_in };
        pts.push(Pos2::new(sc.x + ang.cos() * rad, sc.y + ang.sin() * rad));
    }
    let star_col = if is_fav {
        VIDEO_CLIP_SEL_GOLD
    } else if hover_star {
        Color32::from_rgb(220, 210, 150)
    } else {
        Color32::from_rgb(102, 102, 108)
    };
    if is_fav {
        p.add(egui::Shape::closed_line(pts.clone(), Stroke::new(1.0_f32, star_col)));
        // Fill star using 5 triangles around center
        for i in 0..5 {
            let a = pts[i * 2];
            let b = pts[(i * 2 + 1) % 10];
            let prev = pts[(i * 2 + 9) % 10];
            p.add(egui::Shape::convex_polygon(vec![sc, prev, a, b], star_col, Stroke::NONE));
        }
    } else {
        p.add(egui::Shape::closed_line(pts, Stroke::new(1.0_f32, star_col)));
    }

    if resp.clicked() {
        let clicked_star = resp
            .interact_pointer_pos()
            .is_some_and(|pos| star_rect.contains(pos));
        if clicked_star {
            (false, true)
        } else {
            (true, false)
        }
    } else {
        (false, false)
    }
}

fn ui_track_menu_items(
    ui: &mut egui::Ui,
    ti: usize,
    track_count: usize,
    out: &mut Option<TrackAction>,
) {
    if ui.button("Insert Video Track").clicked() {
        *out = Some(TrackAction::InsertVideo(ti));
        ui.close_menu();
    }
    if ui.button("Insert Audio Track").clicked() {
        *out = Some(TrackAction::InsertAudio(ti));
        ui.close_menu();
    }
    if ui.button("Duplicate Track").clicked() {
        *out = Some(TrackAction::Duplicate(ti));
        ui.close_menu();
    }
    ui.separator();
    if ui.add_enabled(ti > 0, egui::Button::new("Move Track Up")).clicked() {
        *out = Some(TrackAction::MoveUp(ti));
        ui.close_menu();
    }
    if ui
        .add_enabled(ti + 1 < track_count, egui::Button::new("Move Track Down"))
        .clicked()
    {
        *out = Some(TrackAction::MoveDown(ti));
        ui.close_menu();
    }
    ui.separator();
    if ui
        .add_enabled(track_count > 2, egui::Button::new("Delete Track"))
        .clicked()
    {
        *out = Some(TrackAction::Delete(ti));
        ui.close_menu();
    }
}

fn format_peak_db(peak: f32) -> String {
    if peak <= 0.0005 {
        "-inf".to_string()
    } else {
        let db = 20.0 * peak.log10();
        if db <= -60.0 {
            "-inf".to_string()
        } else {
            format!("{db:.1}")
        }
    }
}

fn paint_vertical_stereo_vu(p: &egui::Painter, rect: Rect, peak_l: f32, peak_r: f32) {
    p.rect_filled(rect, 1.0, Color32::from_rgb(16, 16, 16));
    p.rect_stroke(
        rect,
        1.0,
        Stroke::new(0.8_f32, Color32::from_rgb(50, 50, 50)),
        egui::StrokeKind::Inside,
    );

    let draw_ch = |x0: f32, bw: f32, level: f32| {
        let segs = 16;
        let seg_h = (rect.height() - 4.0) / segs as f32;
        let lit = (level.clamp(0.0, 1.0) * segs as f32).round() as usize;
        for i in 0..segs {
            let y_bot = rect.bottom() - 2.0 - i as f32 * seg_h;
            let r = Rect::from_min_max(
                Pos2::new(x0, y_bot - seg_h + 1.1),
                Pos2::new(x0 + bw, y_bot),
            );
            let frac = i as f32 / segs as f32;
            let col = if i < lit {
                if frac > 0.85 {
                    Color32::from_rgb(240, 58, 58)
                } else if frac > 0.65 {
                    Color32::from_rgb(240, 202, 46)
                } else {
                    Color32::from_rgb(46, 208, 92)
                }
            } else {
                Color32::from_rgb(30, 34, 30)
            };
            p.rect_filled(r, 0.0, col);
        }
    };

    let bw = ((rect.width() - 6.0) * 0.5).max(3.0);
    draw_ch(rect.left() + 2.0, bw, peak_l);
    draw_ch(rect.left() + 4.0 + bw, bw, peak_r);
}

fn paint_horizontal_stereo_vu(p: &egui::Painter, rect: Rect, peak_l: f32, peak_r: f32) {
    p.rect_filled(rect, 1.0, Color32::from_rgb(16, 16, 16));
    p.rect_stroke(
        rect,
        1.0,
        Stroke::new(0.8_f32, Color32::from_rgb(52, 52, 52)),
        egui::StrokeKind::Inside,
    );

    let draw_row = |y0: f32, bh: f32, level: f32| {
        let segs = 12;
        let seg_w = (rect.width() - 4.0) / segs as f32;
        let lit = (level.clamp(0.0, 1.0) * segs as f32).round() as usize;
        for i in 0..segs {
            let x0 = rect.left() + 2.0 + i as f32 * seg_w;
            let r = Rect::from_min_max(
                Pos2::new(x0, y0),
                Pos2::new(x0 + seg_w - 1.0, y0 + bh),
            );
            let frac = i as f32 / segs as f32;
            let col = if i < lit {
                if frac > 0.85 {
                    Color32::from_rgb(240, 58, 58)
                } else if frac > 0.65 {
                    Color32::from_rgb(240, 202, 46)
                } else {
                    Color32::from_rgb(46, 208, 92)
                }
            } else {
                Color32::from_rgb(30, 34, 30)
            };
            p.rect_filled(r, 0.0, col);
        }
    };

    let bh = ((rect.height() - 4.0) * 0.5).max(2.0);
    draw_row(rect.top() + 1.5, bh, peak_l);
    draw_row(rect.top() + 2.5 + bh, bh, peak_r);
}

fn format_short_dur(sec: f64) -> String {
    let total = sec.max(0.0).floor() as u64;
    let m = total / 60;
    let s = total % 60;
    format!("{m:02}:{s:02}")
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(2)).collect();
        out.push_str("..");
        out
    }
}

fn vegas_box(ui: &mut egui::Ui, title: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::NONE
        .fill(Color32::from_rgb(34, 34, 34))
        .stroke(Stroke::new(1.0_f32, BORDER_COL))
        .corner_radius(2.0)
        .show(ui, |ui| {
            egui::Frame::NONE
                .fill(Color32::from_rgb(28, 28, 28))
                .inner_margin(egui::Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(
                        egui::RichText::new(title)
                            .strong()
                            .size(11.0)
                            .color(Color32::from_rgb(214, 214, 214)),
                    );
                });
            egui::Frame::NONE
                .inner_margin(egui::Margin::same(7))
                .show(ui, |ui| add_contents(ui));
        });
}

fn configure_vegas_dark_theme(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.window_fill = Color32::from_rgb(34, 34, 34);
    v.window_stroke = Stroke::new(1.0_f32, BORDER_COL);
    v.panel_fill = BG_DOCK;
    v.faint_bg_color = Color32::from_rgb(38, 38, 38);
    v.extreme_bg_color = Color32::from_rgb(20, 20, 20);
    v.widgets.noninteractive.bg_fill = Color32::from_rgb(34, 34, 34);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_COL);
    v.widgets.inactive.bg_fill = Color32::from_rgb(48, 48, 48);
    v.widgets.inactive.corner_radius = egui::CornerRadius::same(2);
    v.widgets.hovered.bg_fill = Color32::from_rgb(62, 62, 62);
    v.widgets.hovered.corner_radius = egui::CornerRadius::same(2);
    v.widgets.active.bg_fill = VEGAS_BLUE;
    v.widgets.active.corner_radius = egui::CornerRadius::same(2);
    v.selection.bg_fill = VEGAS_BLUE;
    v.selection.stroke = Stroke::new(1.0_f32, VEGAS_BLUE_BRIGHT);
    ctx.set_visuals(v);
}
