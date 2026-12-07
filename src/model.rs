use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaKind {
    Video,
    Audio,
    Image,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaAsset {
    pub id: u64,
    pub name: String,
    pub path: PathBuf,
    pub kind: MediaKind,
    pub duration_sec: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub has_audio: bool,
    pub has_video: bool,
    #[serde(default)]
    pub video_codec: String,
    #[serde(default)]
    pub audio_info: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackKind {
    Video,
    Audio,
}

/// VEGAS Pro Resample + Smoothie-grade Frame Blending modes!
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResampleMode {
    DisableResample,
    SmartResample,
    ForceResample,
    WeightedBlend,
    InterpolateBlend,
    OpticalFlow,
}

impl ResampleMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::DisableResample => "Disable Resample",
            Self::SmartResample => "Smart Resample (VEGAS)",
            Self::ForceResample => "Force Resample (VEGAS)",
            Self::WeightedBlend => "Frame Blending (Smoothie)",
            Self::InterpolateBlend => "OpenSVP GPU Interp + Blend (Fastest)",
            Self::OpticalFlow => "Optical Flow (Smooth Slow-Mo)",
        }
    }

    pub fn short_badge(self) -> &'static str {
        match self {
            Self::DisableResample => "NoRS",
            Self::SmartResample => "SmartRS",
            Self::ForceResample => "ForceRS",
            Self::WeightedBlend => "FBlend",
            Self::InterpolateBlend => "Interp+FB",
            Self::OpticalFlow => "OptFlow",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlendWeightCurve {
    Equal,
    Gaussian,
    Pyramid,
    Ascending,
    Descending,
}

impl BlendWeightCurve {
    pub fn label(self) -> &'static str {
        match self {
            Self::Equal => "Equal",
            Self::Gaussian => "Gaussian (Smoothie)",
            Self::Pyramid => "Pyramid",
            Self::Ascending => "Ascending (Trail)",
            Self::Descending => "Descending (Lead)",
        }
    }

    /// Generates raw temporal blending weights for `n` frames.
    pub fn tmix_weights_vec(self, n: u32, intensity: f32) -> Vec<f32> {
        let n = n.clamp(2, 31) as usize;
        let mut w = vec![1.0f32; n];
        let mid = (n as f32 - 1.0) * 0.5;
        let sigma = (n as f32 * 0.44 / intensity.clamp(0.4, 2.0)).max(0.85);
        for (i, slot) in w.iter_mut().enumerate() {
            let x = i as f32;
            *slot = match self {
                Self::Equal => 1.0,
                Self::Gaussian => {
                    let d = (x - mid) / sigma;
                    (-0.5 * d * d).exp().max(0.15)
                }
                Self::Pyramid => {
                    let d = (x - mid).abs() / (mid + 0.5);
                    (1.0 - d * 0.65).max(0.22)
                }
                Self::Ascending => (x + 1.0) / (n as f32),
                Self::Descending => ((n - i) as f32) / (n as f32),
            };
        }
        w
    }

    /// Generates FFmpeg `tmix` normalized weights string for `n` frames.
    pub fn tmix_weights(self, n: u32, intensity: f32) -> String {
        self.tmix_weights_vec(n.clamp(2, 16), intensity)
            .iter()
            .map(|v| format!("{v:.3}"))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyframeEase {
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
}

impl Default for KeyframeEase {
    fn default() -> Self {
        Self::EaseInOut
    }
}

impl KeyframeEase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::EaseIn => "Smooth Ease In",
            Self::EaseOut => "Smooth Ease Out",
            Self::EaseInOut => "Smooth Ease In/Out",
        }
    }

    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            Self::EaseIn => t * t,
            Self::EaseOut => 1.0 - (1.0 - t) * (1.0 - t),
            Self::EaseInOut => t * t * (3.0 - 2.0 * t),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransitionKind {
    Crossfade,
    FadeBlack,
    FlashWhite,
    WipeLeft,
    WipeRight,
    ZoomSlide,
    IrisCircle,
    DiagonalWipe,
    ZoomBlur,
}

impl TransitionKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Crossfade => "Crossfade (Dissolve)",
            Self::FadeBlack => "Dip to Black",
            Self::FlashWhite => "White Beat Flash",
            Self::WipeLeft => "Wipe Left",
            Self::WipeRight => "Wipe Right",
            Self::ZoomSlide => "Slide / Push",
            Self::IrisCircle => "Iris Circle",
            Self::DiagonalWipe => "Linear Diagonal Wipe",
            Self::ZoomBlur => "Zoom Blur",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipFx {
    pub enabled: bool,
    /// -0.4 .. 0.4
    pub brightness: f32,
    /// 0.5 .. 1.8
    pub contrast: f32,
    /// 0.0 .. 2.2
    pub saturation: f32,
    /// 0.5 .. 1.8
    pub gamma: f32,
    /// Vegas Glow / Bloom
    pub glow_enabled: bool,
    pub glow_threshold: f32,
    pub glow_intensity: f32,
    pub glow_radius: f32,
    /// Unsharp mask / sharpen (0..2.0)
    pub sharpen: f32,
    /// Extra Gaussian blur (0..18)
    pub blur_radius: f32,
    /// Vignette (0..1.0)
    pub vignette: f32,
    /// Procedural beat shake
    pub shake_intensity: f32,
    pub shake_freq: f32,
    /// Brief white impact flash at clip start (0..0.45 sec)
    pub flash_in_sec: f32,
    /// Hue shift in degrees (-180.0..=180.0)
    #[serde(default)]
    pub hue_shift: f32,
    /// Color temperature (-1.0..=1.0)
    #[serde(default)]
    pub temperature: f32,
    /// Grayscale mix (0.0..=1.0)
    #[serde(default)]
    pub grayscale: f32,
    /// Invert RGB colors
    #[serde(default)]
    pub invert: bool,
    /// Chromatic aberration / RGB split (0.0..=1.0)
    #[serde(default)]
    pub chroma_aberration: f32,
    /// Horizontal mirror flip
    #[serde(default)]
    pub mirror_x: bool,
    /// Vertical mirror flip
    #[serde(default)]
    pub mirror_y: bool,
    /// Pixelation strength (0.0..=1.0)
    #[serde(default)]
    pub pixelate: f32,
}

impl Default for ClipFx {
    fn default() -> Self {
        Self {
            enabled: true,
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            gamma: 1.0,
            glow_enabled: false,
            glow_threshold: 0.65,
            glow_intensity: 0.45,
            glow_radius: 10.0,
            sharpen: 0.0,
            blur_radius: 0.0,
            vignette: 0.0,
            shake_intensity: 0.0,
            shake_freq: 18.0,
            flash_in_sec: 0.0,
            hue_shift: 0.0,
            temperature: 0.0,
            grayscale: 0.0,
            invert: false,
            chroma_aberration: 0.0,
            mirror_x: false,
            mirror_y: false,
            pixelate: 0.0,
        }
    }
}

fn default_one_f32() -> f32 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PanCrop {
    pub zoom: f32,
    pub pan_x: f32,
    pub pan_y: f32,
    pub rotation_deg: f32,
    #[serde(default)]
    pub animate: bool,
    #[serde(default = "default_one_f32")]
    pub end_zoom: f32,
    #[serde(default)]
    pub end_pan_x: f32,
    #[serde(default)]
    pub end_pan_y: f32,
    #[serde(default)]
    pub end_rotation_deg: f32,
    #[serde(default)]
    pub ease: KeyframeEase,
}

impl Default for PanCrop {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
            rotation_deg: 0.0,
            animate: false,
            end_zoom: 1.0,
            end_pan_x: 0.0,
            end_pan_y: 0.0,
            end_rotation_deg: 0.0,
            ease: KeyframeEase::EaseInOut,
        }
    }
}

impl PanCrop {
    pub fn eval(&self, t_norm: f32) -> (f32, f32, f32, f32) {
        if !self.animate {
            return (self.zoom, self.pan_x, self.pan_y, self.rotation_deg);
        }
        let k = self.ease.apply(t_norm);
        let lerp = |a: f32, b: f32| a + (b - a) * k;
        (
            lerp(self.zoom, self.end_zoom),
            lerp(self.pan_x, self.end_pan_x),
            lerp(self.pan_y, self.end_pan_y),
            lerp(self.rotation_deg, self.end_rotation_deg),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextGenerator {
    pub text: String,
    pub font_size: f32,
    pub color_start: [u8; 3],
    pub color_end: [u8; 3],
    pub pos_x: f32,
    pub pos_y: f32,
    pub shadow: bool,
    pub glow: bool,
}

impl Default for TextGenerator {
    fn default() -> Self {
        Self {
            text: "Text Overlay".to_string(),
            font_size: 110.0,
            color_start: [244, 214, 255],
            color_end: [110, 215, 255],
            pos_x: 0.5,
            pos_y: 0.5,
            shadow: true,
            glow: true,
        }
    }
}

fn default_interp_mult() -> u32 {
    2
}

fn default_svp_speed() -> u8 {
    1
}

fn default_hud_protect() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipEvent {
    pub id: u64,
    pub asset_id: Option<u64>,
    pub name: String,
    pub start_sec: f64,
    pub duration_sec: f64,
    pub source_in_sec: f64,
    /// Playback velocity multiplier (0.1 .. 8.0; Ctrl+drag clip edge in VEGAS!)
    pub speed: f64,
    pub fade_in_sec: f64,
    pub fade_out_sec: f64,
    pub opacity: f32,
    pub gain_db: f32,
    pub resample: ResampleMode,
    pub blend_curve: BlendWeightCurve,
    pub blend_frames: u32,
    pub blend_intensity: f32,
    #[serde(default = "default_interp_mult")]
    pub interp_mult: u32,
    /// OpenSVP GPU speed tier: 0 = Quality, 1 = Fast (2x), 2 = Turbo (3x+), 3 = Ludicrous
    #[serde(default = "default_svp_speed")]
    pub svp_speed: u8,
    /// Protect static HUD / GUI elements with anti-warp masking during optical flow
    #[serde(default = "default_hud_protect")]
    pub hud_protect: bool,
    pub fx: ClipFx,
    pub pan_crop: PanCrop,
    pub transition: TransitionKind,
    pub group_id: Option<u64>,
    pub text_gen: Option<TextGenerator>,
    pub solid_color: Option<[u8; 3]>,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub reversed: bool,
}

impl ClipEvent {
    pub fn end_sec(&self) -> f64 {
        self.start_sec + self.duration_sec
    }

    pub fn new_video(id: u64, asset: &MediaAsset, start_sec: f64, group_id: Option<u64>) -> Self {
        // Default to crisp, natural 240->60fps Frame Blending (4f tight Gaussian — smooth without overblurring!)
        let (resample, blend_frames, blend_intensity) = if asset.fps >= 180.0 {
            (ResampleMode::WeightedBlend, 4, 1.25)
        } else if asset.fps > 65.0 {
            let ratio = (asset.fps / 60.0).round().clamp(3.0, 6.0) as u32;
            (ResampleMode::WeightedBlend, ratio, 1.2)
        } else {
            (ResampleMode::SmartResample, 4, 1.0)
        };
        Self {
            id,
            asset_id: Some(asset.id),
            name: asset.name.clone(),
            start_sec,
            duration_sec: asset.duration_sec.max(0.5),
            source_in_sec: 0.0,
            speed: 1.0,
            fade_in_sec: 0.0,
            fade_out_sec: 0.0,
            opacity: 1.0,
            gain_db: 0.0,
            resample,
            blend_curve: BlendWeightCurve::Gaussian,
            blend_frames,
            blend_intensity,
            interp_mult: 2,
            svp_speed: 1,
            hud_protect: true,
            fx: ClipFx::default(),
            pan_crop: PanCrop::default(),
            transition: TransitionKind::Crossfade,
            group_id,
            text_gen: None,
            solid_color: None,
            muted: false,
            locked: false,
            reversed: false,
        }
    }

    pub fn new_audio(id: u64, asset: &MediaAsset, start_sec: f64, group_id: Option<u64>) -> Self {
        Self {
            id,
            asset_id: Some(asset.id),
            name: asset.name.clone(),
            start_sec,
            duration_sec: asset.duration_sec.max(0.5),
            source_in_sec: 0.0,
            speed: 1.0,
            fade_in_sec: 0.0,
            fade_out_sec: 0.0,
            opacity: 1.0,
            gain_db: 0.0,
            resample: ResampleMode::DisableResample,
            blend_curve: BlendWeightCurve::Equal,
            blend_frames: 2,
            blend_intensity: 1.0,
            interp_mult: 2,
            svp_speed: 1,
            hud_protect: true,
            fx: ClipFx::default(),
            pan_crop: PanCrop::default(),
            transition: TransitionKind::Crossfade,
            group_id,
            text_gen: None,
            solid_color: None,
            muted: false,
            locked: false,
            reversed: false,
        }
    }

    pub fn new_text(id: u64, text: &str, start_sec: f64, duration_sec: f64) -> Self {
        let mut tg = TextGenerator::default();
        tg.text = text.to_string();
        Self {
            id,
            asset_id: None,
            name: format!("Text: {text}"),
            start_sec,
            duration_sec,
            source_in_sec: 0.0,
            speed: 1.0,
            fade_in_sec: 0.2,
            fade_out_sec: 0.2,
            opacity: 1.0,
            gain_db: 0.0,
            resample: ResampleMode::DisableResample,
            blend_curve: BlendWeightCurve::Equal,
            blend_frames: 2,
            blend_intensity: 1.0,
            interp_mult: 2,
            svp_speed: 1,
            hud_protect: true,
            fx: ClipFx::default(),
            pan_crop: PanCrop::default(),
            transition: TransitionKind::Crossfade,
            group_id: None,
            text_gen: Some(tg),
            solid_color: None,
            muted: false,
            locked: false,
            reversed: false,
        }
    }

    pub fn new_solid(id: u64, name: &str, color: [u8; 3], start_sec: f64, duration_sec: f64) -> Self {
        Self {
            id,
            asset_id: None,
            name: name.to_string(),
            start_sec,
            duration_sec,
            source_in_sec: 0.0,
            speed: 1.0,
            fade_in_sec: 0.15,
            fade_out_sec: 0.15,
            opacity: 1.0,
            gain_db: 0.0,
            resample: ResampleMode::DisableResample,
            blend_curve: BlendWeightCurve::Equal,
            blend_frames: 2,
            blend_intensity: 1.0,
            interp_mult: 2,
            svp_speed: 1,
            hud_protect: true,
            fx: ClipFx::default(),
            pan_crop: PanCrop::default(),
            transition: TransitionKind::Crossfade,
            group_id: None,
            text_gen: None,
            solid_color: Some(color),
            muted: false,
            locked: false,
            reversed: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: u64,
    pub name: String,
    pub kind: TrackKind,
    pub muted: bool,
    pub solo: bool,
    pub height: f32,
    /// Video track: opacity (0..1). Audio track: linear gain (0..2, 1.0 = 0 dB).
    pub level: f32,
    /// Audio track pan (-1.0 Left .. +1.0 Right).
    pub pan: f32,
    pub clips: Vec<ClipEvent>,
}

impl Track {
    pub fn new_video(id: u64, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            kind: TrackKind::Video,
            muted: false,
            solo: false,
            height: 82.0,
            level: 1.0,
            pan: 0.0,
            clips: Vec::new(),
        }
    }

    pub fn new_audio(id: u64, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            kind: TrackKind::Audio,
            muted: false,
            solo: false,
            height: 82.0,
            level: 1.0,
            pan: 0.0,
            clips: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub id: u64,
    pub time_sec: f64,
    pub label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RenderEncoder {
    X264Software,
    NvencH264,
    NvencHevc,
}

impl RenderEncoder {
    pub fn label(self) -> &'static str {
        match self {
            Self::NvencH264 => "NVIDIA RTX NVENC H.264 (GPU Fast + HQ)",
            Self::NvencHevc => "NVIDIA RTX NVENC HEVC / H.265 (Best 4K)",
            Self::X264Software => "x264 CPU Software (Fallback)",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderSettings {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub encoder: RenderEncoder,
    pub bitrate_mbps: u32,
    pub audio_kbps: u32,
    pub render_loop_only: bool,
    pub output_path: String,
}

impl Default for RenderSettings {
    fn default() -> Self {
        Self {
            width: 3840,
            height: 2160,
            fps: 60,
            encoder: RenderEncoder::NvencH264,
            bitrate_mbps: 68,
            audio_kbps: 320,
            render_loop_only: false,
            output_path: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegasProject {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub master_volume: f32,
    pub assets: Vec<MediaAsset>,
    pub tracks: Vec<Track>,
    pub markers: Vec<Marker>,
    pub loop_in_sec: f64,
    pub loop_out_sec: f64,
    pub loop_enabled: bool,
    pub snapping: bool,
    pub auto_crossfade: bool,
    pub auto_ripple: bool,
    #[serde(default = "default_project_resample")]
    pub default_resample: ResampleMode,
    #[serde(default = "default_project_blend_curve")]
    pub default_blend_curve: BlendWeightCurve,
    #[serde(default)]
    pub project_notes: String,
    pub render: RenderSettings,
    pub next_id: u64,
}

fn default_project_resample() -> ResampleMode {
    ResampleMode::WeightedBlend
}

fn default_project_blend_curve() -> BlendWeightCurve {
    BlendWeightCurve::Gaussian
}

impl Default for RegasProject {
    fn default() -> Self {
        Self {
            name: "Untitled.regas".to_string(),
            width: 1920,
            height: 1080,
            fps: 60.0,
            master_volume: 1.0,
            assets: Vec::new(),
            tracks: vec![
                Track::new_video(1, "Video"),
                Track::new_audio(2, "Audio"),
            ],
            markers: Vec::new(),
            loop_in_sec: 0.0,
            loop_out_sec: 0.0,
            loop_enabled: false,
            snapping: true,
            auto_crossfade: true,
            auto_ripple: false,
            default_resample: ResampleMode::WeightedBlend,
            default_blend_curve: BlendWeightCurve::Gaussian,
            project_notes: String::new(),
            render: RenderSettings::default(),
            next_id: 10,
        }
    }
}

impl RegasProject {
    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn timeline_duration(&self) -> f64 {
        let mut max_end = 10.0f64;
        for tr in &self.tracks {
            for c in &tr.clips {
                max_end = max_end.max(c.end_sec());
            }
        }
        max_end
    }

    pub fn find_asset(&self, id: u64) -> Option<&MediaAsset> {
        self.assets.iter().find(|a| a.id == id)
    }

    pub fn find_clip_mut(&mut self, clip_id: u64) -> Option<(usize, &mut ClipEvent)> {
        for (ti, tr) in self.tracks.iter_mut().enumerate() {
            if let Some(c) = tr.clips.iter_mut().find(|c| c.id == clip_id) {
                return Some((ti, c));
            }
        }
        None
    }

    pub fn find_clip(&self, clip_id: u64) -> Option<(usize, &ClipEvent)> {
        for (ti, tr) in self.tracks.iter().enumerate() {
            if let Some(c) = tr.clips.iter().find(|c| c.id == clip_id) {
                return Some((ti, c));
            }
        }
        None
    }
}

pub fn format_timecode(sec: f64, fps: f64) -> String {
    let sec = sec.max(0.0);
    let total_sec = sec.floor() as u64;
    let hours = total_sec / 3600;
    let mins = (total_sec % 3600) / 60;
    let secs = total_sec % 60;
    let frames = ((sec - sec.floor()) * fps.max(1.0)).floor() as u64;
    format!("{hours:02}:{mins:02}:{secs:02}.{frames:02}")
}

/// Apply one-click Minecraft VEGAS FX presets to a clip!
pub fn apply_clip_preset(clip: &mut ClipEvent, preset: &str) {
    match preset {
        "interp_butter_240" => {
            clip.resample = ResampleMode::InterpolateBlend;
            clip.blend_curve = BlendWeightCurve::Gaussian;
            clip.blend_frames = 5;
            clip.blend_intensity = 1.25;
            clip.interp_mult = 2;
            clip.svp_speed = 1;
            clip.hud_protect = true;
        }
        "interp_turbo_240" => {
            clip.resample = ResampleMode::InterpolateBlend;
            clip.blend_curve = BlendWeightCurve::Gaussian;
            clip.blend_frames = 5;
            clip.blend_intensity = 1.3;
            clip.interp_mult = 2;
            clip.svp_speed = 2;
            clip.hud_protect = true;
        }
        "butter_240_60" => {
            clip.resample = ResampleMode::WeightedBlend;
            clip.blend_curve = BlendWeightCurve::Gaussian;
            clip.blend_frames = 4;
            clip.blend_intensity = 1.25;
        }
        "shutter_360_240" => {
            clip.resample = ResampleMode::WeightedBlend;
            clip.blend_curve = BlendWeightCurve::Equal;
            clip.blend_frames = 4;
            clip.blend_intensity = 1.0;
        }
        "ultra_silky_240" => {
            clip.resample = ResampleMode::WeightedBlend;
            clip.blend_curve = BlendWeightCurve::Gaussian;
            clip.blend_frames = 8;
            clip.blend_intensity = 0.85;
        }
        "smoothie_60" => {
            clip.resample = ResampleMode::WeightedBlend;
            clip.blend_curve = BlendWeightCurve::Gaussian;
            clip.blend_frames = 6;
            clip.blend_intensity = 1.05;
        }
        "vegas_smart" => {
            clip.resample = ResampleMode::SmartResample;
            clip.blend_frames = 4;
        }
        "vibrant_cc" => {
            clip.fx.enabled = true;
            clip.fx.brightness = 0.02;
            clip.fx.contrast = 1.12;
            clip.fx.saturation = 1.24;
            clip.fx.gamma = 1.02;
            clip.fx.sharpen = 0.35;
        }
        "hypixel_glow" => {
            clip.fx.enabled = true;
            clip.fx.contrast = 1.08;
            clip.fx.saturation = 1.18;
            clip.fx.glow_enabled = true;
            clip.fx.glow_threshold = 0.62;
            clip.fx.glow_intensity = 0.42;
            clip.fx.glow_radius = 12.0;
            clip.fx.vignette = 0.18;
        }
        "beat_impact" => {
            clip.fx.enabled = true;
            clip.fx.flash_in_sec = 0.18;
            clip.fx.shake_intensity = 0.38;
            clip.fx.shake_freq = 22.0;
        }
        "slowmo_half" => {
            let old_speed = clip.speed.max(0.05);
            clip.speed = 0.5;
            clip.duration_sec = (clip.duration_sec * (old_speed / 0.5)).max(0.2);
            clip.resample = ResampleMode::OpticalFlow;
        }
        "rgb_beat_drop" => {
            clip.fx.enabled = true;
            clip.fx.chroma_aberration = 0.45;
            clip.fx.flash_in_sec = 0.16;
            clip.fx.shake_intensity = 0.35;
            clip.fx.contrast = 1.12;
        }
        "cinematic_zoom" => {
            clip.pan_crop.animate = true;
            clip.pan_crop.zoom = 1.0;
            clip.pan_crop.end_zoom = 1.14;
            clip.pan_crop.ease = KeyframeEase::EaseInOut;
        }
        "noir_bw" => {
            clip.fx.enabled = true;
            clip.fx.grayscale = 1.0;
            clip.fx.contrast = 1.22;
            clip.fx.vignette = 0.35;
        }
        "reset_fx" => {
            clip.fx = ClipFx::default();
            clip.pan_crop = PanCrop::default();
        }
        _ => {}
    }
}
