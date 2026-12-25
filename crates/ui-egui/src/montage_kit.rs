//! Shared Lyric, Storytelling & AE Montage Engine for both Human UI and AI MCP tools.
//!
//! Turns tedious multi-track kinetic-lyric / PiP chorus-drop / beat-hit /
//! documentary-card / 3D-Polaroid / punch-zoom workflows into clean 1-step,
//! fully undoable timeline operations:
//! - Kinetic / Karaoke / Chorus Pop / Stretched Glow / Wave Bounce / Arc Scatter / Wide Ghost lyric tracks
//! - PiP Chorus Drop over animated Cosmic Stars, Acid Bokeh, or Warp Streaks backdrops
//! - Keyframed Beat Impact Hits at any timestamp (Zoom Blur, Kaleidoscope, Neon Flash, Shake, Tile Whip, Ember Letterbox, +1000% Velocity Ramp)
//! - Balanced Neon / Cyber / Ultraviolet / Ember Orange / Toxic Lime / Clean High-FPS looks (with Frame Blend)
//! - Documentary / Storytelling Studio Cards with `{red:word}` / `{pill:gold:HUGE}` inline color markup, framed gameplay insets, and polygon iris reveals
//! - 3D Polaroid Card & 3-Card Perspective Shelf showcases
//! - Smooth Pan/Crop Punch-In Zoom Callouts

use std::collections::BTreeMap;

use bv_core::Tick;
use bv_timeline::pancrop::PanCropKey;
use bv_timeline::{
    ClipId, Effect, EnvelopeKind, EnvelopePoint, Generator, KeyCurve, MediaId, MediaInfo, PluginFx,
    PluginKey, PluginParam, PluginValue, Project, ResampleMode, TrackId, TrackKind,
};

/// Color palette for lyric glow, backdrops, and montage looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MontageTheme {
    #[default]
    NeonMagenta,
    CyberCyan,
    Ultraviolet,
    GoldEmber,
    EmberOrange,
    ToxicLime,
}

impl MontageTheme {
    pub(crate) const ALL: [MontageTheme; 6] = [
        MontageTheme::NeonMagenta,
        MontageTheme::CyberCyan,
        MontageTheme::Ultraviolet,
        MontageTheme::GoldEmber,
        MontageTheme::EmberOrange,
        MontageTheme::ToxicLime,
    ];

    pub(crate) fn parse(s: &str) -> Option<MontageTheme> {
        match s.trim().to_ascii_lowercase().as_str() {
            "magenta" | "neon_magenta" | "pink" => Some(MontageTheme::NeonMagenta),
            "cyan" | "cyber_cyan" | "teal" | "blue" => Some(MontageTheme::CyberCyan),
            "ultraviolet" | "purple" | "violet" => Some(MontageTheme::Ultraviolet),
            "gold" | "gold_ember" | "amber" => Some(MontageTheme::GoldEmber),
            "ember_orange" | "ember" | "flame" | "halloween" | "orange" => {
                Some(MontageTheme::EmberOrange)
            }
            "toxic_lime" | "lime" | "acid" | "toxic" | "green" => Some(MontageTheme::ToxicLime),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            MontageTheme::NeonMagenta => "Neon Magenta",
            MontageTheme::CyberCyan => "Cyber Cyan",
            MontageTheme::Ultraviolet => "Ultraviolet",
            MontageTheme::GoldEmber => "Gold Ember",
            MontageTheme::EmberOrange => "Ember Orange",
            MontageTheme::ToxicLime => "Toxic Lime",
        }
    }

    fn colors(self) -> ThemeColors {
        match self {
            MontageTheme::NeonMagenta => ThemeColors {
                primary: [1.0, 0.86, 0.35],
                accent: [1.0, 0.25, 0.88],
                glow_near: [1.0, 0.68, 0.96],
                glow_far: [0.85, 0.16, 0.92],
                sky: [0.07, 0.015, 0.12],
                milky: [0.92, 0.28, 0.86],
                bokeh1: [1.0, 0.32, 0.88],
                bokeh2: [0.45, 0.78, 1.0],
            },
            MontageTheme::CyberCyan => ThemeColors {
                primary: [0.95, 0.98, 1.0],
                accent: [0.18, 0.95, 1.0],
                glow_near: [0.72, 0.98, 1.0],
                glow_far: [0.12, 0.66, 1.0],
                sky: [0.01, 0.05, 0.10],
                milky: [0.18, 0.84, 0.98],
                bokeh1: [0.18, 0.92, 1.0],
                bokeh2: [0.58, 0.42, 1.0],
            },
            MontageTheme::Ultraviolet => ThemeColors {
                primary: [0.96, 0.92, 1.0],
                accent: [0.68, 0.38, 1.0],
                glow_near: [0.86, 0.72, 1.0],
                glow_far: [0.46, 0.18, 0.98],
                sky: [0.04, 0.015, 0.11],
                milky: [0.62, 0.34, 1.0],
                bokeh1: [0.74, 0.38, 1.0],
                bokeh2: [1.0, 0.36, 0.84],
            },
            MontageTheme::GoldEmber => ThemeColors {
                primary: [1.0, 0.97, 0.88],
                accent: [1.0, 0.66, 0.18],
                glow_near: [1.0, 0.88, 0.62],
                glow_far: [1.0, 0.38, 0.12],
                sky: [0.08, 0.03, 0.01],
                milky: [0.98, 0.56, 0.18],
                bokeh1: [1.0, 0.72, 0.24],
                bokeh2: [1.0, 0.35, 0.20],
            },
            MontageTheme::EmberOrange => ThemeColors {
                primary: [1.0, 0.95, 0.84],
                accent: [1.0, 0.48, 0.14],
                glow_near: [1.0, 0.62, 0.22],
                glow_far: [1.0, 0.25, 0.06],
                sky: [0.06, 0.015, 0.005],
                milky: [1.0, 0.38, 0.10],
                bokeh1: [1.0, 0.48, 0.14],
                bokeh2: [1.0, 0.22, 0.08],
            },
            MontageTheme::ToxicLime => ThemeColors {
                primary: [0.94, 1.0, 0.88],
                accent: [0.50, 1.0, 0.12],
                glow_near: [0.68, 1.0, 0.36],
                glow_far: [0.32, 0.95, 0.05],
                sky: [0.015, 0.05, 0.01],
                milky: [0.42, 0.96, 0.12],
                bokeh1: [0.50, 1.0, 0.12],
                bokeh2: [0.16, 0.92, 0.52],
            },
        }
    }
}

struct ThemeColors {
    primary: [f64; 3],
    accent: [f64; 3],
    glow_near: [f64; 3],
    glow_far: [f64; 3],
    sky: [f64; 3],
    milky: [f64; 3],
    bokeh1: [f64; 3],
    bokeh2: [f64; 3],
}

fn rgb_to_hex(rgb: [f64; 3]) -> String {
    let ch = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02X}{:02X}{:02X}", ch(rgb[0]), ch(rgb[1]), ch(rgb[2]))
}

/// Kinetic lyric visual style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum LyricStyle {
    /// Word-by-word accent-color highlight inside crisp white text.
    #[default]
    Karaoke,
    /// Punchy tilted chorus pops ("Who's that" -> "Chick?") with scale-in snap.
    ChorusPop,
    /// Large glowing centered/lower vocal lyric with zoom-blur bloom entry.
    StretchedGlow,
    /// Bouncy wave-staggered kinetic lyrics (`_Wave_Bounce`) with SuperGlow + DropShadow.
    WaveBounce,
    /// Arc-scattered neon lyrics (`_Arc_Scatter`) with dual-tone SuperGlow.
    ArcScatter,
    /// Wide-tracked uppercase chorus (`_Wide_Echo_Pulse`) with a translucent ghost echo layer behind it.
    WideGhost,
}

impl LyricStyle {
    pub(crate) const ALL: [LyricStyle; 6] = [
        LyricStyle::Karaoke,
        LyricStyle::ChorusPop,
        LyricStyle::StretchedGlow,
        LyricStyle::WaveBounce,
        LyricStyle::ArcScatter,
        LyricStyle::WideGhost,
    ];

    pub(crate) fn parse(s: &str) -> Option<LyricStyle> {
        match s.trim().to_ascii_lowercase().as_str() {
            "karaoke" | "word_highlight" => Some(LyricStyle::Karaoke),
            "chorus_pop" | "pop" | "tilted" => Some(LyricStyle::ChorusPop),
            "stretched_glow" | "glow" | "vocal" => Some(LyricStyle::StretchedGlow),
            "wave_bounce" | "wave" | "bounce" => Some(LyricStyle::WaveBounce),
            "arc_scatter" | "arc" | "scatter" => Some(LyricStyle::ArcScatter),
            "wide_ghost" | "ghost" | "wide_echo" | "echo" => Some(LyricStyle::WideGhost),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            LyricStyle::Karaoke => "Karaoke (Accent Word Highlight)",
            LyricStyle::ChorusPop => "Chorus Pop (Tilted Snap)",
            LyricStyle::StretchedGlow => "Stretched Vocal Glow",
            LyricStyle::WaveBounce => "Wave Bounce (Kinetic Glow)",
            LyricStyle::ArcScatter => "Arc Scatter (Dual-Tone Neon)",
            LyricStyle::WideGhost => "Wide Ghost Chorus (Echo Layer)",
        }
    }
}

/// One timed lyric line.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LyricLine {
    pub(crate) start: Tick,
    pub(crate) end: Tick,
    pub(crate) text: String,
}

/// Returns `false` for pixel/bitmap-style fonts (like Minecraft) that look
/// sharp in Regular weight and overly chunky when forced Bold, and `true`
/// for standard headline fonts.
pub(crate) fn default_bold_for_font(font: &str) -> bool {
    let low = font.to_ascii_lowercase();
    !(low.contains("minecraft")
        || low.contains("mojangles")
        || low.contains("pixel")
        || low.contains("press start"))
}

/// Parameters for generating a complete glowing kinetic lyric track.
#[derive(Clone, Debug)]
pub(crate) struct LyricSequenceSpec {
    pub(crate) lines: Vec<LyricLine>,
    pub(crate) style: LyricStyle,
    pub(crate) theme: MontageTheme,
    pub(crate) font: String,
    pub(crate) bold: bool,
    pub(crate) size: f64,
    pub(crate) location_y: f64,
    pub(crate) glow_amount: f64,
    pub(crate) aberration: f64,
}

/// Beat-hit impact effect presets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ImpactStyle {
    #[default]
    ZoomBlur,
    Kaleidoscope,
    NeonFlash,
    CameraShake,
    VelocityRamp,
    TileWhipHit,
    EmberLetterbox,
}

impl ImpactStyle {
    pub(crate) const ALL: [ImpactStyle; 7] = [
        ImpactStyle::ZoomBlur,
        ImpactStyle::Kaleidoscope,
        ImpactStyle::NeonFlash,
        ImpactStyle::CameraShake,
        ImpactStyle::VelocityRamp,
        ImpactStyle::TileWhipHit,
        ImpactStyle::EmberLetterbox,
    ];

    pub(crate) fn parse(s: &str) -> Option<ImpactStyle> {
        match s.trim().to_ascii_lowercase().as_str() {
            "zoom_blur" | "zoom" => Some(ImpactStyle::ZoomBlur),
            "kaleidoscope" | "mirror" => Some(ImpactStyle::Kaleidoscope),
            "neon_flash" | "glow_flash" | "flash" => Some(ImpactStyle::NeonFlash),
            "camera_shake" | "shake" => Some(ImpactStyle::CameraShake),
            "velocity_ramp" | "velocity" | "speed_ramp" => Some(ImpactStyle::VelocityRamp),
            "tile_whip" | "tile_whip_hit" | "whip" | "whip_hit" => Some(ImpactStyle::TileWhipHit),
            "ember_letterbox" | "letterbox" | "cinema_bars" => Some(ImpactStyle::EmberLetterbox),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            ImpactStyle::ZoomBlur => "Zoom Blur Hit",
            ImpactStyle::Kaleidoscope => "Kaleidoscope Mirror Flash",
            ImpactStyle::NeonFlash => "Neon Glow + RGB Split Flash",
            ImpactStyle::CameraShake => "Camera Shake Impact",
            ImpactStyle::VelocityRamp => "Velocity Beat Ramp (up to +1000%)",
            ImpactStyle::TileWhipHit => "Tile Whip Hit",
            ImpactStyle::EmberLetterbox => "Ember Letterbox Pulse",
        }
    }
}

/// Animated backdrop style for PiP Chorus Drops.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PipBackdrop {
    #[default]
    CosmicStars,
    AcidBokeh,
    WarpStreaks,
}

impl PipBackdrop {
    pub(crate) const ALL: [PipBackdrop; 3] = [
        PipBackdrop::CosmicStars,
        PipBackdrop::AcidBokeh,
        PipBackdrop::WarpStreaks,
    ];

    pub(crate) fn parse(s: &str) -> Option<PipBackdrop> {
        match s.trim().to_ascii_lowercase().as_str() {
            "cosmic_stars" | "cosmic" | "stars" | "night_sky" => Some(PipBackdrop::CosmicStars),
            "acid_bokeh" | "bokeh" | "acid" => Some(PipBackdrop::AcidBokeh),
            "warp_streaks" | "warp" | "streaks" => Some(PipBackdrop::WarpStreaks),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            PipBackdrop::CosmicStars => "Cosmic Stars + Bokeh",
            PipBackdrop::AcidBokeh => "Acid Bokeh Orbs",
            PipBackdrop::WarpStreaks => "Neon Warp Streaks",
        }
    }
}

/// PiP Chorus Drop configuration.
#[derive(Clone, Debug)]
pub(crate) struct PipDropSpec {
    pub(crate) start: Tick,
    pub(crate) end: Tick,
    pub(crate) video_track: Option<TrackId>,
    pub(crate) theme: MontageTheme,
    /// Framed PiP scale (0.35–0.92, default 0.72).
    pub(crate) scale: f64,
    pub(crate) entry_impact: Option<ImpactStyle>,
    pub(crate) backdrop: PipBackdrop,
    /// Optional animated tilt angle in degrees (e.g. -12.0 to +12.0, default 0.0).
    pub(crate) tilt_deg: f64,
    /// Subtle curved-screen Fisheye bulge on the floating PiP card.
    pub(crate) curve_warp: bool,
    /// Soft DropShadow behind the floating PiP card (default true).
    pub(crate) drop_shadow: bool,
}

/// Overall montage look presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MontageLook {
    NeonMagenta,
    CyberCyan,
    Ultraviolet,
    EmberOrange,
    ToxicLime,
    CleanHighFps,
}

impl MontageLook {
    pub(crate) const ALL: [MontageLook; 6] = [
        MontageLook::NeonMagenta,
        MontageLook::CyberCyan,
        MontageLook::Ultraviolet,
        MontageLook::EmberOrange,
        MontageLook::ToxicLime,
        MontageLook::CleanHighFps,
    ];

    pub(crate) fn parse(s: &str) -> Option<MontageLook> {
        match s.trim().to_ascii_lowercase().as_str() {
            "neon_magenta" | "magenta" => Some(MontageLook::NeonMagenta),
            "cyber_cyan" | "cyan" => Some(MontageLook::CyberCyan),
            "ultraviolet" | "purple" => Some(MontageLook::Ultraviolet),
            "ember_orange" | "ember" | "orange" | "halloween" => Some(MontageLook::EmberOrange),
            "toxic_lime" | "lime" | "acid" | "toxic" => Some(MontageLook::ToxicLime),
            "clean_high_fps" | "clean" => Some(MontageLook::CleanHighFps),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            MontageLook::NeonMagenta => "Neon Magenta Glow + Frame Blend",
            MontageLook::CyberCyan => "Cyber Cyan Glow + Frame Blend",
            MontageLook::Ultraviolet => "Ultraviolet Glow + Frame Blend",
            MontageLook::EmberOrange => "Ember Orange Glow + Frame Blend",
            MontageLook::ToxicLime => "Toxic Lime Acid Glow + Frame Blend",
            MontageLook::CleanHighFps => "Clean High-FPS Crisp + Frame Blend",
        }
    }
}

/// Documentary / storytelling stage background style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum StoryStageStyle {
    #[default]
    WhiteStudio,
    DarkVoid,
    TransparentOverlay,
}

impl StoryStageStyle {
    pub(crate) const ALL: [StoryStageStyle; 3] = [
        StoryStageStyle::WhiteStudio,
        StoryStageStyle::DarkVoid,
        StoryStageStyle::TransparentOverlay,
    ];

    pub(crate) fn parse(s: &str) -> Option<StoryStageStyle> {
        match s.trim().to_ascii_lowercase().as_str() {
            "white_studio" | "white" | "studio" => Some(StoryStageStyle::WhiteStudio),
            "dark_void" | "dark" | "black" | "void" => Some(StoryStageStyle::DarkVoid),
            "transparent_overlay" | "overlay" | "transparent" | "gameplay" => {
                Some(StoryStageStyle::TransparentOverlay)
            }
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            StoryStageStyle::WhiteStudio => "White Studio (Soft Vignette)",
            StoryStageStyle::DarkVoid => "Dark Void (Dramatic Black)",
            StoryStageStyle::TransparentOverlay => "Gameplay Overlay (Transparent)",
        }
    }
}

/// Documentary caption entrance animation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum StoryAnim {
    #[default]
    TypewriterFade,
    RecedeFade,
    Pop,
    Static,
}

impl StoryAnim {
    pub(crate) const ALL: [StoryAnim; 4] = [
        StoryAnim::TypewriterFade,
        StoryAnim::RecedeFade,
        StoryAnim::Pop,
        StoryAnim::Static,
    ];

    pub(crate) fn parse(s: &str) -> Option<StoryAnim> {
        match s.trim().to_ascii_lowercase().as_str() {
            "typewriter_fade" | "typewriter" => Some(StoryAnim::TypewriterFade),
            "recede_fade" | "recede" => Some(StoryAnim::RecedeFade),
            "pop" | "popup" => Some(StoryAnim::Pop),
            "static" | "none" => Some(StoryAnim::Static),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            StoryAnim::TypewriterFade => "Typewriter Fade",
            StoryAnim::RecedeFade => "Recede Fade",
            StoryAnim::Pop => "Pop In",
            StoryAnim::Static => "Static (No Animation)",
        }
    }

    pub(crate) fn animation_name(self) -> &'static str {
        match self {
            StoryAnim::TypewriterFade => "_Typewriter_Fade",
            StoryAnim::RecedeFade => "_Recede_Fade",
            StoryAnim::Pop => "_Popup",
            StoryAnim::Static => "",
        }
    }
}

/// Request for creating a studio documentary / storytelling card.
#[derive(Clone, Debug)]
pub(crate) struct StoryCardRequest {
    /// Caption supporting inline color/pill markup like `"he {red:loves} bedwars"` or `"{pill:gold:HUGE}"`.
    pub(crate) text: String,
    pub(crate) stage: StoryStageStyle,
    pub(crate) start: Tick,
    pub(crate) end: Tick,
    pub(crate) animation: StoryAnim,
    pub(crate) font: String,
    pub(crate) size: f64,
    /// Vertical text location 0.0 (bottom) to 1.0 (top). When `None`, defaults to `0.50`
    /// (or `0.78` above a framed gameplay inset).
    pub(crate) location_y: Option<f64>,
    /// Optional media item placed as a framed gameplay inset below the caption.
    pub(crate) inset_media: Option<MediaId>,
    /// Scale of the framed gameplay inset (default `0.56`).
    pub(crate) inset_scale: f64,
    /// Vertical center of the framed gameplay inset 0.0 (bottom) to 1.0 (top).
    /// Defaults to `0.38` when omitted.
    pub(crate) inset_y: Option<f64>,
    /// Attach a hexagon/octagon `PolygonWipe` portal entrance transition.
    pub(crate) iris_wipe_in: bool,
}

/// Created track/clip IDs from [`add_story_card`].
#[derive(Clone, Debug)]
pub(crate) struct StoryCardResult {
    pub(crate) text_track: TrackId,
    pub(crate) text_clip: ClipId,
    pub(crate) backdrop_track: Option<TrackId>,
    pub(crate) backdrop_clip: Option<ClipId>,
    pub(crate) inset_track: Option<TrackId>,
    pub(crate) inset_clip: Option<ClipId>,
}

/// Layout mode for 3D Polaroid showcases.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PolaroidLayout {
    #[default]
    HeroCard,
    Shelf3D,
}

impl PolaroidLayout {
    pub(crate) const ALL: [PolaroidLayout; 2] = [PolaroidLayout::HeroCard, PolaroidLayout::Shelf3D];

    pub(crate) fn parse(s: &str) -> Option<PolaroidLayout> {
        match s.trim().to_ascii_lowercase().as_str() {
            "hero" | "hero_card" | "single" => Some(PolaroidLayout::HeroCard),
            "shelf_3d" | "shelf" | "3d_shelf" | "triple" => Some(PolaroidLayout::Shelf3D),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            PolaroidLayout::HeroCard => "Hero Polaroid Card (1 Clip)",
            PolaroidLayout::Shelf3D => "3D Polaroid Shelf (1–3 Clips)",
        }
    }
}

/// Request for creating a 3D Polaroid card or 3-card shelf showcase.
#[derive(Clone, Debug)]
pub(crate) struct PolaroidShowcaseRequest {
    pub(crate) media: Vec<MediaId>,
    pub(crate) start: Tick,
    pub(crate) end: Tick,
    pub(crate) layout: PolaroidLayout,
    pub(crate) top_caption: Option<String>,
    pub(crate) bottom_caption: Option<String>,
    pub(crate) font: String,
}

/// Created track/clip IDs from [`add_polaroid_showcase`].
#[derive(Clone, Debug)]
pub(crate) struct PolaroidShowcaseResult {
    pub(crate) backdrop_track: TrackId,
    pub(crate) card_tracks: Vec<TrackId>,
    pub(crate) card_clips: Vec<ClipId>,
    pub(crate) caption_track: Option<TrackId>,
    pub(crate) caption_clips: Vec<ClipId>,
}

/// Request for keyframing a smooth Pan/Crop punch-in zoom callout.
#[derive(Clone, Debug)]
pub(crate) struct PunchZoomRequest {
    pub(crate) clip_id: ClipId,
    pub(crate) start: Tick,
    pub(crate) end: Tick,
    /// Target zoom factor (e.g. `1.45`–`3.0`).
    pub(crate) zoom: f64,
    /// Normalized target X (`-1.0` left .. `1.0` right, `0.0` center).
    pub(crate) x: f64,
    /// Normalized target Y (`-1.0` top .. `1.0` bottom, `0.0` center).
    pub(crate) y: f64,
    /// Ease-in and ease-out duration in seconds (default `0.28`).
    pub(crate) ease_secs: f64,
}

/// Resolves a named color or `#RRGGBB` / `#RRGGBBAA` hex token into canonical `#RRGGBB(AA)` hex.
fn resolve_markup_color(token: &str, default_hex: &str) -> Option<String> {
    let t = token.trim();
    if let Some(hex) = t.strip_prefix('#') {
        if (hex.len() == 6 || hex.len() == 8) && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(format!("#{}", hex.to_ascii_uppercase()));
        }
        return None;
    }
    let named = match t.to_ascii_lowercase().as_str() {
        "red" => "#E62229",
        "crimson" => "#D91E36",
        "pink" | "magenta" => "#FF3B9A",
        "green" => "#22C55E",
        "emerald" => "#10B981",
        "lime" => "#84CC16",
        "cyan" | "teal" => "#06D6F2",
        "blue" => "#3B82F6",
        "gold" => "#F5B700",
        "yellow" => "#FACC15",
        "orange" => "#FF6B1A",
        "purple" | "violet" => "#A855F7",
        "white" => "#FFFFFF",
        "gray" | "grey" => "#9CA3AF",
        "black" => "#111111",
        "default" => return Some(default_hex.to_string()),
        _ => return None,
    };
    Some(named.to_string())
}

fn contrasting_text_for_hex(hex: &str) -> &'static str {
    let h = hex.trim_start_matches('#');
    if h.len() < 6 {
        return "#FFFFFF";
    }
    let r = u8::from_str_radix(&h[0..2], 16).unwrap_or(0) as f64 / 255.0;
    let g = u8::from_str_radix(&h[2..4], 16).unwrap_or(0) as f64 / 255.0;
    let b = u8::from_str_radix(&h[4..6], 16).unwrap_or(0) as f64 / 255.0;
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    if luma > 0.62 { "#141414" } else { "#FFFFFF" }
}

/// Converts intuitive inline color & pill markup into `(plain_text, titles_styles)`
/// using exact UTF-8 character indices for `org.regas.TitlesText`.
///
/// Supported syntax:
/// - `{red:loves}`, `{crimson:one}`, `{green:500}`, `{#FF44CC:word}`
/// - `{pill:gold:HUGE}`, `{pill:#FFCC00:HUGE}`, `{bg:red:LIVE}`
pub(crate) fn parse_colored_markup(input: &str, default_hex: &str) -> (String, String) {
    let mut plain = String::with_capacity(input.len());
    let mut runs: Vec<String> = Vec::new();
    let mut char_pos = 0usize;

    let bytes = input.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'{'
            && let Some(rel_close) = input[i + 1..].find('}')
        {
            let inner = &input[i + 1..i + 1 + rel_close];
            let mut matched = false;

            // Check `{pill:<color>:<text>}` or `{bg:<color>:<text>}` first.
            if let Some((kind, rest)) = inner.split_once(':') {
                let kind_low = kind.trim().to_ascii_lowercase();
                if (kind_low == "pill" || kind_low == "bg")
                    && let Some((col_tok, body)) = rest.split_once(':')
                    && let Some(bg_hex) = resolve_markup_color(col_tok, default_hex)
                {
                    let start = char_pos;
                    plain.push_str(body);
                    char_pos += body.chars().count();
                    if char_pos > start {
                        let fg = contrasting_text_for_hex(&bg_hex);
                        runs.push(format!("{start} {char_pos} bg={bg_hex};color={fg};bold=1;"));
                    }
                    matched = true;
                } else if let Some(col_hex) = resolve_markup_color(kind, default_hex) {
                    let start = char_pos;
                    plain.push_str(rest);
                    char_pos += rest.chars().count();
                    if char_pos > start {
                        runs.push(format!("{start} {char_pos} color={col_hex};bold=1;"));
                    }
                    matched = true;
                }
            }

            if matched {
                i += rel_close + 2;
                continue;
            }
        }

        // Copy one UTF-8 character verbatim.
        let ch = input[i..].chars().next().unwrap();
        plain.push(ch);
        char_pos += 1;
        i += ch.len_utf8();
    }

    (plain, runs.join("\n"))
}

/// Parses LRC-timestamped lyrics (`[0:30.20] I just wanna Dance`) or plain
/// lines (auto-placed on beat markers or evenly from `fallback_start` by
/// `default_line_secs`).
pub(crate) fn parse_lyric_script(
    raw: &str,
    markers: &[Tick],
    fallback_start: Tick,
    default_line_secs: f64,
) -> Vec<LyricLine> {
    let mut timed: Vec<(Tick, String)> = Vec::new();
    let mut untimed: Vec<String> = Vec::new();

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((t, text)) = parse_lrc_line(trimmed) {
            if !text.is_empty() {
                timed.push((t, text));
            }
        } else {
            untimed.push(trimmed.to_string());
        }
    }

    let step = Tick::from_seconds_f64(default_line_secs.clamp(0.4, 10.0));
    if !timed.is_empty() {
        timed.sort_by_key(|(t, _)| *t);
        let mut out = Vec::with_capacity(timed.len());
        for i in 0..timed.len() {
            let start = timed[i].0;
            let end = timed
                .get(i + 1)
                .map(|(next, _)| (*next).min(start + Tick::from_seconds(6)))
                .unwrap_or(start + step)
                .max(start + Tick::from_seconds_f64(0.25));
            out.push(LyricLine {
                start,
                end,
                text: timed[i].1.clone(),
            });
        }
        return out;
    }

    let usable_markers: Vec<Tick> = markers
        .iter()
        .copied()
        .filter(|&m| m >= fallback_start)
        .collect();
    let mut out = Vec::with_capacity(untimed.len());
    for (i, text) in untimed.into_iter().enumerate() {
        let (start, end) = if i < usable_markers.len() {
            let s = usable_markers[i];
            let e = usable_markers
                .get(i + 1)
                .copied()
                .unwrap_or(s + step)
                .max(s + Tick::from_seconds_f64(0.25));
            (s, e)
        } else {
            let s = fallback_start + Tick(step.0 * i as i64);
            (s, s + step)
        };
        out.push(LyricLine { start, end, text });
    }
    out
}

fn parse_lrc_line(line: &str) -> Option<(Tick, String)> {
    let rest = line.strip_prefix('[')?;
    let (ts, text) = rest.split_once(']')?;
    let mut parts = ts.trim().split(':');
    let mins: f64 = parts.next()?.parse().ok()?;
    let secs: f64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || mins < 0.0 || secs < 0.0 {
        return None;
    }
    Some((
        Tick::from_seconds_f64(mins * 60.0 + secs),
        text.trim().to_string(),
    ))
}

fn num_param(v: Vec<f64>) -> PluginParam {
    PluginParam {
        value: PluginValue::Num(v),
        keys: Vec::new(),
    }
}

fn text_param(s: impl Into<String>) -> PluginParam {
    PluginParam {
        value: PluginValue::Text(s.into()),
        keys: Vec::new(),
    }
}

fn key_num(at: Tick, v: Vec<f64>, curve: KeyCurve) -> PluginKey {
    PluginKey {
        at,
        value: PluginValue::Num(v),
        curve,
        handles: Vec::new(),
    }
}

/// Builds a keyframed pulse parameter peaking at `offset` and decaying back to
/// `rest` after `decay`. When `offset > 0`, adds a neutral lead-in keyframe right
/// before `offset` so the effect remains inactive before the beat hit.
fn pulse_param(rest: f64, peak: f64, offset: Tick, decay: Tick) -> PluginParam {
    let mut keys = Vec::with_capacity(3);
    if offset > Tick::ZERO {
        let lead = (offset - Tick::from_seconds_f64(0.02)).max(Tick::ZERO);
        keys.push(key_num(lead, vec![rest], KeyCurve::Linear));
    }
    keys.push(key_num(offset, vec![peak], KeyCurve::Smooth));
    keys.push(key_num(offset + decay, vec![rest], KeyCurve::Smooth));
    PluginParam {
        value: PluginValue::Num(vec![rest]),
        keys,
    }
}

fn super_glow_fx(theme: MontageTheme, strength: f64) -> Effect {
    let c = theme.colors();
    let s = strength.clamp(0.0, 200.0);
    let mut params = BTreeMap::new();
    params.insert("near".into(), num_param(vec![s]));
    params.insert("nearColor".into(), num_param(c.glow_near.to_vec()));
    params.insert("middle".into(), num_param(vec![s * 0.75]));
    params.insert("middleColor".into(), num_param(c.glow_far.to_vec()));
    params.insert("far".into(), num_param(vec![s * 0.45]));
    params.insert("farColor".into(), num_param(c.glow_far.to_vec()));
    Effect::plugin(PluginFx {
        id: format!("{}SuperGlow", bv_engine::plugins::PACK_PREFIX),
        version: [1, 0],
        name: "Super Glow".to_string(),
        params,
    })
}

fn aberration_fx(amount: f64) -> Effect {
    let mut params = BTreeMap::new();
    params.insert("way".into(), num_param(vec![0.0]));
    params.insert("center".into(), num_param(vec![0.5, 0.5]));
    params.insert("zoom".into(), num_param(vec![amount.clamp(-20.0, 20.0)]));
    params.insert("clear".into(), num_param(vec![8.0]));
    Effect::plugin(PluginFx {
        id: format!("{}Aberration", bv_engine::plugins::PACK_PREFIX),
        version: [1, 0],
        name: "Chromatic Aberration".to_string(),
        params,
    })
}

fn drop_shadow_fx(distance: f64, angle: f64, size: f64, opacity: f64) -> Effect {
    let mut params = BTreeMap::new();
    params.insert("distance".into(), num_param(vec![distance]));
    params.insert("angle".into(), num_param(vec![angle]));
    params.insert("size".into(), num_param(vec![size]));
    params.insert("opacity".into(), num_param(vec![opacity]));
    params.insert("color".into(), num_param(vec![0.0, 0.0, 0.0]));
    params.insert("alone".into(), num_param(vec![0.0]));
    Effect::plugin(PluginFx {
        id: format!("{}DropShadow", bv_engine::plugins::PACK_PREFIX),
        version: [1, 0],
        name: "Drop Shadow".to_string(),
        params,
    })
}

fn solid_color_generator(rgba: [f64; 4]) -> PluginFx {
    let mut params = BTreeMap::new();
    params.insert("color".into(), num_param(rgba.to_vec()));
    PluginFx {
        id: "org.regas.SolidColor".to_string(),
        version: [1, 0],
        name: "Solid Color".to_string(),
        params,
    }
}

fn polygon_wipe_fx(sides: f64) -> PluginFx {
    let mut params = BTreeMap::new();
    params.insert("center".into(), num_param(vec![0.5, 0.5]));
    params.insert("points".into(), num_param(vec![sides.clamp(3.0, 16.0)]));
    params.insert("angle".into(), num_param(vec![0.0]));
    params.insert("stretch".into(), num_param(vec![100.0]));
    params.insert("moves".into(), num_param(vec![0.0]));
    PluginFx {
        id: format!("{}PolygonWipe", bv_engine::plugins::PACK_PREFIX),
        version: [1, 0],
        name: "Polygon Wipe".to_string(),
        params,
    }
}

struct TitlesOpts<'a> {
    text: &'a str,
    font: &'a str,
    bold: bool,
    size: f64,
    loc_y: f64,
    color: [f64; 4],
    styles: Option<String>,
    tracking: f64,
    animation: Option<&'a str>,
    outline_width: f64,
    shadow: bool,
    bg_corner_radius: f64,
    bg_padding: f64,
}

fn titles_plugin_ext(o: TitlesOpts<'_>) -> PluginFx {
    let mut params = BTreeMap::new();
    params.insert("text".into(), text_param(o.text));
    params.insert("font".into(), text_param(o.font));
    params.insert("size".into(), num_param(vec![o.size]));
    params.insert("bold".into(), num_param(vec![if o.bold { 1.0 } else { 0.0 }]));
    params.insert("justification".into(), num_param(vec![1.0])); // Center
    params.insert("anchor".into(), num_param(vec![4.0])); // Center
    params.insert("location".into(), num_param(vec![0.5, o.loc_y]));
    params.insert("textColor".into(), num_param(o.color.to_vec()));
    params.insert("background".into(), num_param(vec![0.0, 0.0, 0.0, 0.0]));
    params.insert(
        "backgroundCornerRadius".into(),
        num_param(vec![o.bg_corner_radius.clamp(0.0, 1.0)]),
    );
    params.insert(
        "backgroundPadding".into(),
        num_param(vec![o.bg_padding.clamp(0.0, 1.0)]),
    );
    params.insert("tracking".into(), num_param(vec![o.tracking]));
    params.insert("outlineWidth".into(), num_param(vec![o.outline_width]));
    params.insert("outlineColor".into(), num_param(vec![0.0, 0.0, 0.0, 0.92]));
    params.insert(
        "shadowEnable".into(),
        num_param(vec![if o.shadow { 1.0 } else { 0.0 }]),
    );
    params.insert("shadowColor".into(), num_param(vec![0.0, 0.0, 0.0, 0.85]));
    params.insert("shadowOffsetX".into(), num_param(vec![0.012]));
    params.insert("shadowOffsetY".into(), num_param(vec![0.015]));
    params.insert("shadowBlur".into(), num_param(vec![0.025]));
    if let Some(st) = o.styles
        && !st.is_empty()
    {
        params.insert("styles".into(), text_param(st));
    }
    if let Some(anim) = o.animation
        && !anim.is_empty()
    {
        params.insert("animationName".into(), text_param(anim));
    }
    PluginFx {
        id: bv_engine::plugins::TITLES_ID.to_string(),
        version: [2, 0],
        name: "Titles & Text".to_string(),
        params,
    }
}

fn titles_plugin(
    text: &str,
    font: &str,
    size: f64,
    loc_y: f64,
    color: [f64; 3],
    styles: Option<String>,
    tracking: f64,
) -> PluginFx {
    titles_plugin_ext(TitlesOpts {
        text,
        font,
        bold: default_bold_for_font(font),
        size,
        loc_y,
        color: [color[0], color[1], color[2], 1.0],
        styles,
        tracking,
        animation: None,
        outline_width: 0.0,
        shadow: false,
        bg_corner_radius: 0.0,
        bg_padding: 0.0,
    })
}

/// Inserts a glowing kinetic lyric track at the top of the timeline and returns
/// `(track_id, created_clip_ids)`.
pub(crate) fn add_lyric_sequence(
    p: &mut Project,
    spec: &LyricSequenceSpec,
) -> (TrackId, Vec<ClipId>) {
    let track_id = p.insert_track_at(TrackKind::Video, 0);
    let c = spec.theme.colors();

    // For WideGhost, also create a soft translucent echo track directly below the main Lyrics track.
    let ghost_track = if spec.style == LyricStyle::WideGhost {
        let gt = p.insert_track_at(TrackKind::Video, 1);
        if let Some(t) = p.track_by_id_mut(gt) {
            t.name = "Lyrics Echo (Ghost)".to_string();
            t.level = 0.42;
            if spec.glow_amount > 0.5 {
                t.effects
                    .push(super_glow_fx(spec.theme, (spec.glow_amount * 1.15).min(200.0)));
            }
        }
        Some(gt)
    } else {
        None
    };

    if let Some(t) = p.track_by_id_mut(track_id) {
        t.name = format!("Lyrics ({})", spec.style.label());
        if spec.glow_amount > 0.5 {
            t.effects.push(super_glow_fx(spec.theme, spec.glow_amount));
        }
        if spec.aberration.abs() > 0.05 {
            t.effects.push(aberration_fx(spec.aberration));
        }
    }

    let accent_hex = rgb_to_hex(c.accent);
    let accent_pill = format!("{accent_hex}2E");
    let min_dur = p.min_clip_duration();
    let mut created = Vec::new();

    for (line_idx, line) in spec.lines.iter().enumerate() {
        let total = (line.end - line.start).max(min_dur);
        match spec.style {
            LyricStyle::Karaoke => {
                // Crisp white base phrase with the active word highlighted in vivid accent color + subtle pill!
                let words = word_char_spans(&line.text);
                if words.is_empty() {
                    continue;
                }
                let n = words.len();
                let slice_ticks = (total.0 / n as i64).max(min_dur.0);
                for (wi, (ch_start, ch_end)) in words.into_iter().enumerate() {
                    let clip_start = line.start + Tick(slice_ticks * wi as i64);
                    let clip_end = if wi + 1 == n {
                        line.end.max(clip_start + min_dur)
                    } else {
                        (clip_start + Tick(slice_ticks)).max(clip_start + min_dur)
                    };
                    let pop_size = (spec.size * 1.22).round();
                    let style_run = format!(
                        "{ch_start} {ch_end} color={accent_hex};bg={accent_pill};size={pop_size};bold=1;"
                    );
                    let fx = titles_plugin_ext(TitlesOpts {
                        text: &line.text,
                        font: &spec.font,
                        bold: spec.bold,
                        size: spec.size,
                        loc_y: spec.location_y,
                        color: [0.98, 0.98, 1.0, 1.0],
                        styles: Some(style_run),
                        tracking: 0.0,
                        animation: None,
                        outline_width: 2.0,
                        shadow: true,
                        bg_corner_radius: 0.45,
                        bg_padding: 0.16,
                    });
                    let info = MediaInfo::generated(Generator::Plugin(Box::new(fx)), &p.settings);
                    let m = p.add_media(info);
                    if let Ok(ids) = p.insert_media(m, clip_start, Some(track_id), None)
                        && let Some(&cid) = ids.first()
                    {
                        let _ = p.set_clip_duration(cid, (clip_end - clip_start).max(min_dur));
                        created.push(cid);
                    }
                }
            }
            LyricStyle::ChorusPop => {
                let color = if line_idx % 2 == 0 {
                    c.accent
                } else {
                    c.primary
                };
                let tilt = if line_idx % 2 == 0 { -6.5 } else { 6.5 };
                let fx = titles_plugin_ext(TitlesOpts {
                    text: &line.text,
                    font: &spec.font,
                    bold: spec.bold,
                    size: spec.size * 1.28,
                    loc_y: spec.location_y,
                    color: [color[0], color[1], color[2], 1.0],
                    styles: None,
                    tracking: 0.04,
                    animation: None,
                    outline_width: 0.0,
                    shadow: false,
                    bg_corner_radius: 0.0,
                    bg_padding: 0.0,
                });
                let info = MediaInfo::generated(Generator::Plugin(Box::new(fx)), &p.settings);
                let m = p.add_media(info);
                if let Ok(ids) = p.insert_media(m, line.start, Some(track_id), None)
                    && let Some(&cid) = ids.first()
                {
                    let _ = p.set_clip_duration(cid, total);
                    if let Some(clip) = p.clip_mut(cid) {
                        clip.effects.push(pip_pop_fx(tilt, 1.30, 1.0, 0.14));
                    }
                    created.push(cid);
                }
            }
            LyricStyle::StretchedGlow => {
                let color = if line_idx % 2 == 0 {
                    c.accent
                } else {
                    c.primary
                };
                let fx = titles_plugin_ext(TitlesOpts {
                    text: &line.text,
                    font: &spec.font,
                    bold: spec.bold,
                    size: spec.size * 1.35,
                    loc_y: spec.location_y,
                    color: [color[0], color[1], color[2], 1.0],
                    styles: None,
                    tracking: 0.18,
                    animation: None,
                    outline_width: 0.0,
                    shadow: false,
                    bg_corner_radius: 0.0,
                    bg_padding: 0.0,
                });
                let info = MediaInfo::generated(Generator::Plugin(Box::new(fx)), &p.settings);
                let m = p.add_media(info);
                if let Ok(ids) = p.insert_media(m, line.start, Some(track_id), None)
                    && let Some(&cid) = ids.first()
                {
                    let _ = p.set_clip_duration(cid, total);
                    if let Some(clip) = p.clip_mut(cid) {
                        clip.effects.push(zoom_blur_hit_fx(1.0, Tick::ZERO));
                    }
                    created.push(cid);
                }
            }
            LyricStyle::WaveBounce => {
                let color = if line_idx % 2 == 0 {
                    c.primary
                } else {
                    c.accent
                };
                let fx = titles_plugin_ext(TitlesOpts {
                    text: &line.text,
                    font: &spec.font,
                    bold: spec.bold,
                    size: spec.size * 1.15,
                    loc_y: spec.location_y,
                    color: [color[0], color[1], color[2], 1.0],
                    styles: None,
                    tracking: 0.04,
                    animation: Some("_Wave_Bounce"),
                    outline_width: 0.0,
                    shadow: false,
                    bg_corner_radius: 0.0,
                    bg_padding: 0.0,
                });
                let info = MediaInfo::generated(Generator::Plugin(Box::new(fx)), &p.settings);
                let m = p.add_media(info);
                if let Ok(ids) = p.insert_media(m, line.start, Some(track_id), None)
                    && let Some(&cid) = ids.first()
                {
                    let _ = p.set_clip_duration(cid, total);
                    created.push(cid);
                }
            }
            LyricStyle::ArcScatter => {
                let color = if line_idx % 2 == 0 {
                    c.accent
                } else {
                    c.glow_near
                };
                let fx = titles_plugin_ext(TitlesOpts {
                    text: &line.text,
                    font: &spec.font,
                    bold: spec.bold,
                    size: spec.size * 1.2,
                    loc_y: spec.location_y,
                    color: [color[0], color[1], color[2], 1.0],
                    styles: None,
                    tracking: 0.06,
                    animation: Some("_Arc_Scatter"),
                    outline_width: 0.0,
                    shadow: false,
                    bg_corner_radius: 0.0,
                    bg_padding: 0.0,
                });
                let info = MediaInfo::generated(Generator::Plugin(Box::new(fx)), &p.settings);
                let m = p.add_media(info);
                if let Ok(ids) = p.insert_media(m, line.start, Some(track_id), None)
                    && let Some(&cid) = ids.first()
                {
                    let _ = p.set_clip_duration(cid, total);
                    created.push(cid);
                }
            }
            LyricStyle::WideGhost => {
                let upper = line.text.to_uppercase();
                let main_fx = titles_plugin_ext(TitlesOpts {
                    text: &upper,
                    font: &spec.font,
                    bold: spec.bold,
                    size: spec.size * 1.38,
                    loc_y: spec.location_y,
                    color: [c.primary[0], c.primary[1], c.primary[2], 1.0],
                    styles: None,
                    tracking: 0.22,
                    animation: Some("_Wide_Echo_Pulse"),
                    outline_width: 0.0,
                    shadow: false,
                    bg_corner_radius: 0.0,
                    bg_padding: 0.0,
                });
                let info = MediaInfo::generated(Generator::Plugin(Box::new(main_fx)), &p.settings);
                let m = p.add_media(info);
                if let Ok(ids) = p.insert_media(m, line.start, Some(track_id), None)
                    && let Some(&cid) = ids.first()
                {
                    let _ = p.set_clip_duration(cid, total);
                    created.push(cid);
                }

                if let Some(gt) = ghost_track {
                    let ghost_fx = titles_plugin_ext(TitlesOpts {
                        text: &upper,
                        font: &spec.font,
                        bold: spec.bold,
                        size: spec.size * 1.66,
                        loc_y: (spec.location_y + 0.015).clamp(0.05, 0.95),
                        color: [c.accent[0], c.accent[1], c.accent[2], 0.38],
                        styles: None,
                        tracking: 0.28,
                        animation: Some("_Wide_Echo_Pulse"),
                        outline_width: 0.0,
                        shadow: false,
                        bg_corner_radius: 0.0,
                        bg_padding: 0.0,
                    });
                    let ginfo =
                        MediaInfo::generated(Generator::Plugin(Box::new(ghost_fx)), &p.settings);
                    let gm = p.add_media(ginfo);
                    let ghost_start = line.start + Tick::from_seconds_f64(0.05);
                    if let Ok(gids) = p.insert_media(gm, ghost_start, Some(gt), None)
                        && let Some(&gcid) = gids.first()
                    {
                        let _ = p.set_clip_duration(gcid, total);
                        created.push(gcid);
                    }
                }
            }
        }
    }

    (track_id, created)
}

/// Returns `(char_start, char_end)` spans for each whitespace-delimited word.
fn word_char_spans(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut in_word = false;
    let mut start = 0usize;
    for (ci, ch) in text.chars().enumerate() {
        if ch.is_whitespace() {
            if in_word {
                out.push((start, ci));
                in_word = false;
            }
        } else if !in_word {
            start = ci;
            in_word = true;
        }
    }
    if in_word {
        out.push((start, text.chars().count()));
    }
    out
}

fn pip_pop_fx(angle_deg: f64, from_scale: f64, to_scale: f64, duration_secs: f64) -> Effect {
    let end = Tick::from_seconds_f64(duration_secs.max(0.05));
    let mut params = BTreeMap::new();
    params.insert("location".into(), num_param(vec![0.5, 0.5]));
    params.insert("angle".into(), num_param(vec![angle_deg]));
    let scale_anim = PluginParam {
        value: PluginValue::Num(vec![to_scale]),
        keys: vec![
            key_num(Tick::ZERO, vec![from_scale], KeyCurve::Smooth),
            key_num(end, vec![to_scale], KeyCurve::Smooth),
        ],
    };
    params.insert("scaleX".into(), scale_anim.clone());
    params.insert("scaleY".into(), scale_anim);
    Effect::plugin(PluginFx {
        id: "org.regas.PictureInPicture".to_string(),
        version: [1, 0],
        name: "Picture In Picture".to_string(),
        params,
    })
}

fn zoom_blur_hit_fx(intensity: f32, offset: Tick) -> Effect {
    let peak = (28.0 * f64::from(intensity.clamp(0.2, 2.5))).min(60.0);
    let decay = Tick::from_seconds_f64(0.24);
    let mut params = BTreeMap::new();
    params.insert("center".into(), num_param(vec![0.5, 0.5]));
    params.insert("clear".into(), num_param(vec![6.0]));
    params.insert("zoom".into(), pulse_param(0.0, peak, offset, decay));
    Effect::plugin(PluginFx {
        id: format!("{}ZoomSpinBlur", bv_engine::plugins::PACK_PREFIX),
        version: [1, 0],
        name: "Zoom & Spin Blur (Beat Hit)".to_string(),
        params,
    })
}

fn kaleidoscope_hit_fx(intensity: f32, offset: Tick) -> Vec<Effect> {
    let decay = Tick::from_seconds_f64(0.28);
    let k = f64::from(intensity.clamp(0.2, 2.0));
    let mut kparams = BTreeMap::new();
    kparams.insert("center".into(), num_param(vec![0.5, 0.5]));
    kparams.insert("sides".into(), num_param(vec![4.0]));
    kparams.insert("kind".into(), num_param(vec![0.0]));
    kparams.insert(
        "zoom".into(),
        pulse_param(100.0, 100.0 + 45.0 * k, offset, decay),
    );
    kparams.insert("spin".into(), pulse_param(0.0, 24.0 * k, offset, decay));
    let kaleid = Effect::plugin(PluginFx {
        id: format!("{}Kaleidoscope", bv_engine::plugins::PACK_PREFIX),
        version: [1, 0],
        name: "Kaleidoscope (Beat Flash)".to_string(),
        params: kparams,
    });
    vec![kaleid, zoom_blur_hit_fx(intensity * 1.1, offset)]
}

fn neon_flash_hit_fx(intensity: f32, offset: Tick) -> Vec<Effect> {
    let decay = Tick::from_seconds_f64(0.25);
    let k = f64::from(intensity.clamp(0.2, 2.5));
    let mut gparams = BTreeMap::new();
    gparams.insert(
        "near".into(),
        pulse_param(0.0, (160.0 * k).min(300.0), offset, decay),
    );
    gparams.insert(
        "middle".into(),
        pulse_param(0.0, (115.0 * k).min(300.0), offset, decay),
    );
    gparams.insert("far".into(), num_param(vec![0.0]));
    let glow = Effect::plugin(PluginFx {
        id: format!("{}SuperGlow", bv_engine::plugins::PACK_PREFIX),
        version: [1, 0],
        name: "Super Glow (Beat Flash)".to_string(),
        params: gparams,
    });

    let mut aparams = BTreeMap::new();
    aparams.insert("way".into(), num_param(vec![0.0]));
    aparams.insert("center".into(), num_param(vec![0.5, 0.5]));
    aparams.insert(
        "zoom".into(),
        pulse_param(0.0, (8.0 * k).min(20.0), offset, decay),
    );
    let rgb = Effect::plugin(PluginFx {
        id: format!("{}Aberration", bv_engine::plugins::PACK_PREFIX),
        version: [1, 0],
        name: "Chromatic Aberration (Beat Flash)".to_string(),
        params: aparams,
    });
    vec![glow, rgb]
}

fn camera_shake_hit_fx(intensity: f32, offset: Tick) -> Effect {
    let s = (6.5 * f64::from(intensity.clamp(0.2, 2.5))).min(18.0);
    let decay = Tick::from_seconds_f64(0.22);
    let mut params = BTreeMap::new();
    params.insert("style".into(), num_param(vec![1.0]));
    params.insert("rate".into(), num_param(vec![5.5]));
    params.insert("moveX".into(), pulse_param(0.0, s, offset, decay));
    params.insert("moveY".into(), pulse_param(0.0, s * 0.85, offset, decay));
    params.insert("turn".into(), pulse_param(0.0, s * 0.45, offset, decay));
    params.insert("zoom".into(), pulse_param(0.0, s * 0.9, offset, decay));
    params.insert("rough".into(), num_param(vec![55.0]));
    params.insert("blur".into(), num_param(vec![70.0]));
    params.insert("scale".into(), num_param(vec![107.0]));
    Effect::plugin(PluginFx {
        id: format!("{}CameraShake", bv_engine::plugins::PACK_PREFIX),
        version: [1, 0],
        name: "Camera Shake (Beat Impact)".to_string(),
        params,
    })
}

fn tile_whip_hit_fx(intensity: f32, offset: Tick) -> Vec<Effect> {
    let k = f64::from(intensity.clamp(0.2, 2.5));
    let decay = Tick::from_seconds_f64(0.22);

    // 1. Fast horizontal directional blur whip
    let mut bparams = BTreeMap::new();
    bparams.insert("angle".into(), num_param(vec![0.0]));
    bparams.insert("edges".into(), num_param(vec![2.0])); // Mirror tiles
    bparams.insert(
        "length".into(),
        pulse_param(0.0, (28.0 * k).min(60.0), offset, decay),
    );
    let dblur = Effect::plugin(PluginFx {
        id: format!("{}DirectionalBlur", bv_engine::plugins::PACK_PREFIX),
        version: [1, 0],
        name: "Directional Blur (Whip Hit)".to_string(),
        params: bparams,
    });

    // 2. RGB split flash
    let mut aparams = BTreeMap::new();
    aparams.insert("way".into(), num_param(vec![0.0]));
    aparams.insert("center".into(), num_param(vec![0.5, 0.5]));
    aparams.insert(
        "zoom".into(),
        pulse_param(0.0, (7.5 * k).min(20.0), offset, decay),
    );
    let rgb = Effect::plugin(PluginFx {
        id: format!("{}Aberration", bv_engine::plugins::PACK_PREFIX),
        version: [1, 0],
        name: "Chromatic Aberration (Whip Hit)".to_string(),
        params: aparams,
    });

    // 3. Horizontal Transform kick with mirrored edges
    let shift_x = (0.5 + 0.08 * k).clamp(0.52, 0.72);
    let mut pos_keys = Vec::with_capacity(3);
    if offset > Tick::ZERO {
        let lead = (offset - Tick::from_seconds_f64(0.02)).max(Tick::ZERO);
        pos_keys.push(key_num(lead, vec![0.5, 0.5], KeyCurve::Linear));
    }
    pos_keys.push(key_num(offset, vec![shift_x, 0.5], KeyCurve::Smooth));
    pos_keys.push(key_num(offset + decay, vec![0.5, 0.5], KeyCurve::Smooth));

    let mut tparams = BTreeMap::new();
    tparams.insert(
        "position".into(),
        PluginParam {
            value: PluginValue::Num(vec![0.5, 0.5]),
            keys: pos_keys,
        },
    );
    tparams.insert("pivot".into(), num_param(vec![0.5, 0.5]));
    tparams.insert(
        "scale".into(),
        pulse_param(100.0, (100.0 + 8.0 * k).min(125.0), offset, decay),
    );
    tparams.insert("edges".into(), num_param(vec![2.0])); // Mirror
    let xform = Effect::plugin(PluginFx {
        id: format!("{}Transform", bv_engine::plugins::PACK_PREFIX),
        version: [1, 0],
        name: "Transform (Whip Kick)".to_string(),
        params: tparams,
    });

    vec![dblur, rgb, xform]
}

fn ember_letterbox_hit_fx(intensity: f32, offset: Tick, dur: Tick) -> Vec<Effect> {
    let k = f64::from(intensity.clamp(0.2, 2.5));
    let crop_y = (1.0 - 0.22 * k.min(1.4)).clamp(0.64, 0.92);
    let ease = Tick::from_seconds_f64(0.18);
    let hold_end = (offset + Tick::from_seconds_f64(0.55)).min(dur);
    let release = (hold_end + ease).min(dur.max(offset + ease));

    let mut y_keys = Vec::with_capacity(4);
    if offset > Tick::ZERO {
        let lead = (offset - Tick::from_seconds_f64(0.04)).max(Tick::ZERO);
        y_keys.push(key_num(lead, vec![1.0], KeyCurve::Smooth));
    }
    y_keys.push(key_num(offset + Tick::from_seconds_f64(0.06), vec![crop_y], KeyCurve::Smooth));
    if hold_end > offset + Tick::from_seconds_f64(0.08) {
        y_keys.push(key_num(hold_end, vec![crop_y], KeyCurve::Smooth));
    }
    if release > hold_end {
        y_keys.push(key_num(release, vec![1.0], KeyCurve::Smooth));
    }

    let mut cparams = BTreeMap::new();
    cparams.insert("anchor".into(), num_param(vec![0.0])); // Center
    cparams.insert("xCrop".into(), num_param(vec![1.0]));
    cparams.insert(
        "yCrop".into(),
        PluginParam {
            value: PluginValue::Num(vec![crop_y]),
            keys: y_keys,
        },
    );
    cparams.insert("location".into(), num_param(vec![0.5, 0.5]));
    let crop = Effect::plugin(PluginFx {
        id: "org.regas.Crop".to_string(),
        version: [2, 0],
        name: "Letterbox Framing (Ember)".to_string(),
        params: cparams,
    });

    let c = MontageTheme::EmberOrange.colors();
    let decay = Tick::from_seconds_f64(0.32);
    let mut gparams = BTreeMap::new();
    gparams.insert(
        "near".into(),
        pulse_param(0.0, (130.0 * k).min(260.0), offset, decay),
    );
    gparams.insert("nearColor".into(), num_param(c.glow_near.to_vec()));
    gparams.insert(
        "middle".into(),
        pulse_param(0.0, (90.0 * k).min(220.0), offset, decay),
    );
    gparams.insert("middleColor".into(), num_param(c.glow_far.to_vec()));
    gparams.insert("far".into(), num_param(vec![0.0]));
    let glow = Effect::plugin(PluginFx {
        id: format!("{}SuperGlow", bv_engine::plugins::PACK_PREFIX),
        version: [1, 0],
        name: "Super Glow (Ember Pulse)".to_string(),
        params: gparams,
    });

    vec![crop, glow]
}

/// Applies a keyframed beat-impact preset to `clip_id` at an optional timeline
/// timestamp `at` (defaults to clip start when `None`). Returns `true` if applied.
pub(crate) fn add_beat_impact(
    p: &mut Project,
    clip_id: ClipId,
    style: ImpactStyle,
    intensity: f32,
    at: Option<Tick>,
) -> bool {
    let Some((clip_start, dur)) = p.clip(clip_id).map(|c| (c.start, c.duration)) else {
        return false;
    };
    let offset = match at {
        Some(t) => (t - clip_start).clamp(Tick::ZERO, dur),
        None => Tick::ZERO,
    };

    match style {
        ImpactStyle::ZoomBlur => {
            if let Some(c) = p.clip_mut(clip_id) {
                c.effects.push(zoom_blur_hit_fx(intensity, offset));
                return true;
            }
        }
        ImpactStyle::Kaleidoscope => {
            if let Some(c) = p.clip_mut(clip_id) {
                c.effects.extend(kaleidoscope_hit_fx(intensity, offset));
                return true;
            }
        }
        ImpactStyle::NeonFlash => {
            if let Some(c) = p.clip_mut(clip_id) {
                c.effects.extend(neon_flash_hit_fx(intensity, offset));
                return true;
            }
        }
        ImpactStyle::CameraShake => {
            if let Some(c) = p.clip_mut(clip_id) {
                c.effects.push(camera_shake_hit_fx(intensity, offset));
                return true;
            }
        }
        ImpactStyle::TileWhipHit => {
            if let Some(c) = p.clip_mut(clip_id) {
                c.effects.extend(tile_whip_hit_fx(intensity, offset));
                return true;
            }
        }
        ImpactStyle::EmberLetterbox => {
            if let Some(c) = p.clip_mut(clip_id) {
                c.effects
                    .extend(ember_letterbox_hit_fx(intensity, offset, dur));
                return true;
            }
        }
        ImpactStyle::VelocityRamp => {
            if p.clip(clip_id).and_then(|c| c.velocity()).is_none()
                && p.toggle_event_envelope(clip_id, EnvelopeKind::Velocity)
                    .is_err()
            {
                return false;
            }
            let k = intensity.clamp(0.2, 2.5);
            // Uses the new +1000% velocity envelope ceiling (-1.0..=10.0):
            // at intensity 1.0 -> 450% spike into 35% slow-mo dip back to 100%;
            // higher intensity scales smoothly up to 850%!
            let peak = (1.5 + 3.0 * k).clamp(1.6, 8.5);
            let dip = (0.55 - 0.20 * k).clamp(0.15, 0.65);
            let rem = (dur - offset).max(Tick::from_seconds_f64(0.15));
            let t_peak = offset + Tick::from_seconds_f64(0.14).min(Tick(rem.0 / 3));
            let t_dip = offset + Tick::from_seconds_f64(0.45).min(Tick(rem.0 * 2 / 3));
            let t_end = dur.max(t_dip + Tick::from_seconds_f64(0.1));

            let mut pts = Vec::with_capacity(5);
            if offset > Tick::ZERO {
                pts.push(EnvelopePoint {
                    at: Tick::ZERO,
                    value: 1.0,
                    curve: KeyCurve::Linear,
                });
                let lead = (offset - Tick::from_seconds_f64(0.04)).max(Tick::ZERO);
                if lead > Tick::ZERO {
                    pts.push(EnvelopePoint {
                        at: lead,
                        value: 1.0,
                        curve: KeyCurve::Smooth,
                    });
                }
            }
            pts.push(EnvelopePoint {
                at: offset,
                value: peak,
                curve: KeyCurve::Smooth,
            });
            pts.push(EnvelopePoint {
                at: t_peak,
                value: dip,
                curve: KeyCurve::Smooth,
            });
            pts.push(EnvelopePoint {
                at: t_dip,
                value: 1.0,
                curve: KeyCurve::Smooth,
            });
            pts.push(EnvelopePoint {
                at: t_end,
                value: 1.0,
                curve: KeyCurve::Linear,
            });

            if let Some(c) = p.clip_mut(clip_id)
                && let Some(env) = c
                    .envelopes
                    .iter_mut()
                    .find(|e| e.kind == EnvelopeKind::Velocity)
            {
                env.points = pts;
                return true;
            }
        }
    }
    false
}

/// Shrinks gameplay during `[spec.start, spec.end]` into a smooth framed PiP box
/// over an animated backdrop track (Cosmic Stars, Acid Bokeh, or Warp Streaks)
/// placed below it. Returns `(backdrop_track_id, affected_clip_ids)`.
pub(crate) fn add_pip_chorus_drop(
    p: &mut Project,
    spec: &PipDropSpec,
) -> Result<(TrackId, Vec<ClipId>), String> {
    if spec.end <= spec.start {
        return Err("End time must be after start time.".into());
    }
    let video_track = spec
        .video_track
        .or_else(|| {
            p.tracks
                .iter()
                .find(|t| t.kind == TrackKind::Video && !t.name.starts_with("Lyrics"))
                .map(|t| t.id)
        })
        .or_else(|| {
            p.tracks
                .iter()
                .find(|t| t.kind == TrackKind::Video)
                .map(|t| t.id)
        })
        .ok_or_else(|| "No video track found for PiP Chorus Drop.".to_string())?;

    // Split any clips on `video_track` crossing `spec.start` or `spec.end`.
    for pt in [spec.start, spec.end] {
        let hit = p
            .track(video_track)
            .and_then(|t| t.clips.iter().find(|c| pt > c.start && pt < c.end()))
            .map(|c| c.id);
        if let Some(id) = hit {
            let _ = p.split(id, pt);
        }
    }

    // Collect clips inside [spec.start, spec.end].
    let affected: Vec<ClipId> = p
        .track(video_track)
        .map(|t| {
            t.clips
                .iter()
                .filter(|c| {
                    let mid = c.start + Tick(c.duration.0 / 2);
                    mid >= spec.start && mid <= spec.end
                })
                .map(|c| c.id)
                .collect()
        })
        .unwrap_or_default();

    let scale = spec.scale.clamp(0.35, 0.92);
    let tilt = spec.tilt_deg.clamp(-30.0, 30.0);
    let ease = Tick::from_seconds_f64(0.24);
    for (idx, &cid) in affected.iter().enumerate() {
        let is_first = idx == 0;
        let is_last = idx + 1 == affected.len();
        let dur = p.clip(cid).map(|c| c.duration).unwrap_or(Tick::SECOND);

        let mut scale_keys = Vec::new();
        if is_first {
            scale_keys.push(key_num(Tick::ZERO, vec![1.0], KeyCurve::Smooth));
            scale_keys.push(key_num(ease.min(Tick(dur.0 / 2)), vec![scale], KeyCurve::Smooth));
        } else {
            scale_keys.push(key_num(Tick::ZERO, vec![scale], KeyCurve::Smooth));
        }
        if is_last && dur > ease {
            scale_keys.push(key_num((dur - ease).max(Tick::ZERO), vec![scale], KeyCurve::Smooth));
            scale_keys.push(key_num(dur, vec![1.0], KeyCurve::Smooth));
        }

        let angle_param = if tilt.abs() > 0.05 {
            let mid_t = Tick(dur.0 / 2);
            let mut akeys = Vec::new();
            if is_first {
                akeys.push(key_num(Tick::ZERO, vec![0.0], KeyCurve::Smooth));
                akeys.push(key_num(ease.min(mid_t), vec![tilt], KeyCurve::Smooth));
            } else {
                akeys.push(key_num(Tick::ZERO, vec![tilt], KeyCurve::Smooth));
            }
            if mid_t > ease {
                akeys.push(key_num(mid_t, vec![-tilt * 0.65], KeyCurve::Smooth));
            }
            if is_last && dur > ease {
                akeys.push(key_num(dur, vec![0.0], KeyCurve::Smooth));
            } else {
                akeys.push(key_num(dur, vec![tilt * 0.8], KeyCurve::Smooth));
            }
            PluginParam {
                value: PluginValue::Num(vec![tilt]),
                keys: akeys,
            }
        } else {
            num_param(vec![0.0])
        };

        let mut pip_params = BTreeMap::new();
        pip_params.insert("location".into(), num_param(vec![0.5, 0.5]));
        pip_params.insert("angle".into(), angle_param);
        let sp = PluginParam {
            value: PluginValue::Num(vec![scale]),
            keys: scale_keys,
        };
        pip_params.insert("scaleX".into(), sp.clone());
        pip_params.insert("scaleY".into(), sp);
        let pip_fx = Effect::plugin(PluginFx {
            id: "org.regas.PictureInPicture".to_string(),
            version: [1, 0],
            name: "Picture In Picture (Chorus Drop)".to_string(),
            params: pip_params,
        });

        let mut vig_params = BTreeMap::new();
        vig_params.insert("amount".into(), num_param(vec![26.0]));
        vig_params.insert("soft".into(), num_param(vec![55.0]));
        let vig_fx = Effect::plugin(PluginFx {
            id: format!("{}LensVignette", bv_engine::plugins::PACK_PREFIX),
            version: [1, 0],
            name: "Lens Vignette".to_string(),
            params: vig_params,
        });

        if let Some(c) = p.clip_mut(cid) {
            if spec.curve_warp {
                let mut fparams = BTreeMap::new();
                fparams.insert("amount".into(), num_param(vec![18.0]));
                fparams.insert("center".into(), num_param(vec![0.5, 0.5]));
                fparams.insert("zoom".into(), num_param(vec![103.0]));
                fparams.insert("squeeze".into(), num_param(vec![100.0]));
                fparams.insert("spread".into(), num_param(vec![8.0]));
                fparams.insert("edges".into(), num_param(vec![0.0]));
                c.effects.push(Effect::plugin(PluginFx {
                    id: format!("{}Fisheye", bv_engine::plugins::PACK_PREFIX),
                    version: [1, 0],
                    name: "Fisheye (Curved Screen)".to_string(),
                    params: fparams,
                }));
            }
            c.effects.push(vig_fx);
            c.effects.push(pip_fx);
            if spec.drop_shadow {
                c.effects.push(drop_shadow_fx(3.0, -55.0, 3.5, 75.0));
            }
        }
        if is_first
            && let Some(impact) = spec.entry_impact
        {
            add_beat_impact(p, cid, impact, 1.0, None);
        }
    }

    // Insert the animated backdrop track directly BELOW the gameplay video track.
    let insert_at = p
        .track_index(video_track)
        .map(|i| i + 1)
        .unwrap_or(p.tracks.len());
    let backdrop_track = p.insert_track_at(TrackKind::Video, insert_at);
    let c = spec.theme.colors();

    let gen_fx = match spec.backdrop {
        PipBackdrop::CosmicStars => {
            if let Some(t) = p.track_by_id_mut(backdrop_track) {
                t.name = format!("Cosmic Backdrop ({})", spec.theme.label());
                let mut bparams = BTreeMap::new();
                bparams.insert("brightness".into(), num_param(vec![90.0]));
                bparams.insert("size".into(), num_param(vec![9.0]));
                bparams.insert("count".into(), num_param(vec![45.0]));
                bparams.insert("color".into(), num_param(c.bokeh1.to_vec()));
                bparams.insert("color2".into(), num_param(c.bokeh2.to_vec()));
                bparams.insert("speed".into(), num_param(vec![4.5]));
                t.effects.push(Effect::plugin(PluginFx {
                    id: format!("{}BokehLights", bv_engine::plugins::PACK_PREFIX),
                    version: [1, 0],
                    name: "Bokeh Lights".to_string(),
                    params: bparams,
                }));
            }
            let mut sky_params = BTreeMap::new();
            sky_params.insert("count".into(), num_param(vec![65.0]));
            sky_params.insert("twinkle".into(), num_param(vec![55.0]));
            sky_params.insert("way".into(), num_param(vec![75.0]));
            sky_params.insert("c1".into(), num_param(c.sky.to_vec()));
            sky_params.insert("c2".into(), num_param(vec![1.0, 1.0, 1.0]));
            sky_params.insert("c3".into(), num_param(c.milky.to_vec()));
            sky_params.insert("brightness".into(), num_param(vec![135.0]));
            sky_params.insert("speed".into(), num_param(vec![2.2]));
            PluginFx {
                id: format!("{}NightSky", bv_engine::plugins::PACK_PREFIX),
                version: [1, 0],
                name: "Night Sky".to_string(),
                params: sky_params,
            }
        }
        PipBackdrop::AcidBokeh => {
            if let Some(t) = p.track_by_id_mut(backdrop_track) {
                t.name = format!("Acid Bokeh Backdrop ({})", spec.theme.label());
            }
            let mut params = BTreeMap::new();
            params.insert("color".into(), num_param(c.accent.to_vec()));
            params.insert("bgColor".into(), num_param(c.sky.to_vec()));
            params.insert("count".into(), num_param(vec![60.0]));
            params.insert("size".into(), num_param(vec![16.0]));
            params.insert("speed".into(), num_param(vec![0.75]));
            params.insert("softness".into(), num_param(vec![45.0]));
            params.insert("glow".into(), num_param(vec![145.0]));
            params.insert("seed".into(), num_param(vec![7.0]));
            PluginFx {
                id: format!("{}AcidBokeh", bv_engine::plugins::PACK_PREFIX),
                version: [1, 0],
                name: "Acid Bokeh".to_string(),
                params,
            }
        }
        PipBackdrop::WarpStreaks => {
            if let Some(t) = p.track_by_id_mut(backdrop_track) {
                t.name = format!("Warp Streaks Backdrop ({})", spec.theme.label());
            }
            let mut params = BTreeMap::new();
            params.insert("colorA".into(), num_param(c.accent.to_vec()));
            params.insert("colorB".into(), num_param(c.bokeh2.to_vec()));
            params.insert("bgColor".into(), num_param(c.sky.to_vec()));
            params.insert("density".into(), num_param(vec![62.0]));
            params.insert("speed".into(), num_param(vec![1.6]));
            params.insert("length".into(), num_param(vec![52.0]));
            params.insert("angle".into(), num_param(vec![10.0]));
            params.insert("glow".into(), num_param(vec![145.0]));
            params.insert("seed".into(), num_param(vec![13.0]));
            PluginFx {
                id: format!("{}WarpStreaks", bv_engine::plugins::PACK_PREFIX),
                version: [1, 0],
                name: "Warp Streaks".to_string(),
                params,
            }
        }
    };

    let info = MediaInfo::generated(Generator::Plugin(Box::new(gen_fx)), &p.settings);
    let m = p.add_media(info);
    let dur = (spec.end - spec.start).max(p.min_clip_duration());
    if let Ok(ids) = p.insert_media(m, spec.start, Some(backdrop_track), None)
        && let Some(&bid) = ids.first()
    {
        let _ = p.set_clip_duration(bid, dur);
    }

    Ok((backdrop_track, affected))
}

/// Applies a balanced montage look (glow, color tint, subtle RGB fringe) to the
/// target video track (or Video Output when `track` is `None`) and enables
/// smooth linear-light `FrameBlend` resampling on the project.
///
/// Replaces any existing `HueSaturation`, `SuperGlow`, or `Aberration` on that
/// target so re-applying a look stays clean and idempotent.
pub(crate) fn apply_montage_look(p: &mut Project, track: Option<TrackId>, look: MontageLook) {
    p.settings.resample = ResampleMode::FrameBlend;

    // Keep gameplay crisp and undistorted: clean vibrant color grade without
    // permanent chromatic aberration smearing or full-time HUD glow blur
    // (beat impacts and transitions supply punchy glow/RGB flashes).
    let effects = match look {
        MontageLook::NeonMagenta => {
            let mut hs = BTreeMap::new();
            hs.insert("saturation".into(), num_param(vec![114.0]));
            hs.insert("vibrance".into(), num_param(vec![18.0]));
            hs.insert("tint".into(), num_param(vec![1.0, 0.35, 0.92]));
            hs.insert("tintAmount".into(), num_param(vec![8.0]));
            vec![Effect::plugin(PluginFx {
                id: format!("{}HueSaturation", bv_engine::plugins::PACK_PREFIX),
                version: [1, 0],
                name: "Hue & Saturation".to_string(),
                params: hs,
            })]
        }
        MontageLook::CyberCyan => {
            let mut hs = BTreeMap::new();
            hs.insert("saturation".into(), num_param(vec![112.0]));
            hs.insert("vibrance".into(), num_param(vec![16.0]));
            hs.insert("tint".into(), num_param(vec![0.18, 0.94, 1.0]));
            hs.insert("tintAmount".into(), num_param(vec![8.0]));
            vec![Effect::plugin(PluginFx {
                id: format!("{}HueSaturation", bv_engine::plugins::PACK_PREFIX),
                version: [1, 0],
                name: "Hue & Saturation".to_string(),
                params: hs,
            })]
        }
        MontageLook::Ultraviolet => {
            let mut hs = BTreeMap::new();
            hs.insert("saturation".into(), num_param(vec![114.0]));
            hs.insert("vibrance".into(), num_param(vec![18.0]));
            hs.insert("tint".into(), num_param(vec![0.68, 0.36, 1.0]));
            hs.insert("tintAmount".into(), num_param(vec![9.0]));
            vec![Effect::plugin(PluginFx {
                id: format!("{}HueSaturation", bv_engine::plugins::PACK_PREFIX),
                version: [1, 0],
                name: "Hue & Saturation".to_string(),
                params: hs,
            })]
        }
        MontageLook::EmberOrange => {
            let mut hs = BTreeMap::new();
            hs.insert("saturation".into(), num_param(vec![116.0]));
            hs.insert("vibrance".into(), num_param(vec![20.0]));
            hs.insert("tint".into(), num_param(vec![1.0, 0.48, 0.14]));
            hs.insert("tintAmount".into(), num_param(vec![10.0]));
            vec![Effect::plugin(PluginFx {
                id: format!("{}HueSaturation", bv_engine::plugins::PACK_PREFIX),
                version: [1, 0],
                name: "Hue & Saturation".to_string(),
                params: hs,
            })]
        }
        MontageLook::ToxicLime => {
            let mut hs = BTreeMap::new();
            hs.insert("saturation".into(), num_param(vec![118.0]));
            hs.insert("vibrance".into(), num_param(vec![22.0]));
            hs.insert("tint".into(), num_param(vec![0.50, 1.0, 0.12]));
            hs.insert("tintAmount".into(), num_param(vec![9.0]));
            vec![Effect::plugin(PluginFx {
                id: format!("{}HueSaturation", bv_engine::plugins::PACK_PREFIX),
                version: [1, 0],
                name: "Hue & Saturation".to_string(),
                params: hs,
            })]
        }
        MontageLook::CleanHighFps => {
            let mut hs = BTreeMap::new();
            hs.insert("saturation".into(), num_param(vec![108.0]));
            hs.insert("vibrance".into(), num_param(vec![12.0]));
            vec![Effect::plugin(PluginFx {
                id: format!("{}HueSaturation", bv_engine::plugins::PACK_PREFIX),
                version: [1, 0],
                name: "Hue & Saturation".to_string(),
                params: hs,
            })]
        }
    };

    let hs_id = format!("{}HueSaturation", bv_engine::plugins::PACK_PREFIX);
    let glow_id = format!("{}SuperGlow", bv_engine::plugins::PACK_PREFIX);
    let rgb_id = format!("{}Aberration", bv_engine::plugins::PACK_PREFIX);
    let is_look_fx = |e: &Effect| {
        e.plugin
            .as_ref()
            .is_some_and(|fx| fx.id == hs_id || fx.id == glow_id || fx.id == rgb_id)
    };

    if let Some(tid) = track {
        if let Some(t) = p.track_by_id_mut(tid) {
            t.effects.retain(|e| !is_look_fx(e));
            t.effects.extend(effects);
        }
    } else {
        p.video_output_fx.retain(|e| !is_look_fx(e));
        p.video_output_fx.extend(effects);
    }
}

/// Builds a documentary / storytelling card with inline color/pill highlights,
/// optional studio stage backdrop (`WhiteStudio` / `DarkVoid` / `TransparentOverlay`),
/// optional framed gameplay inset, and optional `PolygonWipe` portal reveal.
pub(crate) fn add_story_card(
    p: &mut Project,
    req: &StoryCardRequest,
) -> Result<StoryCardResult, String> {
    if req.end <= req.start {
        return Err("End time must be after start time.".into());
    }
    if req.text.trim().is_empty() {
        return Err("Story card text cannot be empty.".into());
    }
    if let Some(mid) = req.inset_media
        && p.media(mid).is_none()
    {
        return Err(format!("Inset media {} does not exist.", mid.0));
    }

    let dur = (req.end - req.start).max(p.min_clip_duration());
    let has_inset = req.inset_media.is_some();

    let (base_rgba, default_hex, outline_width, shadow) = match req.stage {
        StoryStageStyle::WhiteStudio => ([0.10, 0.10, 0.10, 1.0], "#1A1A1A", 0.0, false),
        StoryStageStyle::DarkVoid => ([0.96, 0.96, 0.96, 1.0], "#F5F5F5", 0.0, true),
        StoryStageStyle::TransparentOverlay => ([0.98, 0.98, 0.98, 1.0], "#FAFAFA", 2.0, true),
    };

    let (plain, styles) = parse_colored_markup(req.text.trim(), default_hex);
    let loc_y = req
        .location_y
        .unwrap_or(if has_inset { 0.78 } else { 0.50 })
        .clamp(0.06, 0.94);

    // Layer order (top -> bottom):
    // 0: Story Text
    // 1: Optional Framed Gameplay Inset
    // 2: Optional Stage Backdrop (WhiteStudio or DarkVoid)
    let text_track = p.insert_track_at(TrackKind::Video, 0);
    if let Some(t) = p.track_by_id_mut(text_track) {
        t.name = format!("Story Card ({})", req.stage.label());
    }

    let mut next_idx = 1usize;
    let mut inset_track = None;
    let mut inset_clip = None;
    if let Some(mid) = req.inset_media {
        let it = p.insert_track_at(TrackKind::Video, next_idx);
        next_idx += 1;
        if let Some(t) = p.track_by_id_mut(it) {
            t.name = "Story Gameplay Inset".to_string();
        }
        let ids = p
            .insert_media(mid, req.start, Some(it), None)
            .map_err(|e| format!("Could not insert inset media: {e}"))?;
        if let Some(&cid) = ids.first() {
            let _ = p.set_clip_duration(cid, dur);
            let sc = req.inset_scale.clamp(0.20, 0.90);
            let iy = req.inset_y.unwrap_or(0.38).clamp(0.10, 0.90);
            let mut pip_params = BTreeMap::new();
            pip_params.insert("location".into(), num_param(vec![0.5, iy]));
            pip_params.insert("angle".into(), num_param(vec![0.0]));
            pip_params.insert("scaleX".into(), num_param(vec![sc]));
            pip_params.insert("scaleY".into(), num_param(vec![sc]));
            let pip_fx = Effect::plugin(PluginFx {
                id: "org.regas.PictureInPicture".to_string(),
                version: [1, 0],
                name: "Picture In Picture (Story Inset)".to_string(),
                params: pip_params,
            });
            if let Some(c) = p.clip_mut(cid) {
                c.effects.push(pip_fx);
                c.effects.push(drop_shadow_fx(2.8, -55.0, 3.2, 68.0));
            }
            inset_track = Some(it);
            inset_clip = Some(cid);
        }
    }

    let mut backdrop_track = None;
    let mut backdrop_clip = None;
    if req.stage != StoryStageStyle::TransparentOverlay {
        let bt = p.insert_track_at(TrackKind::Video, next_idx);
        if let Some(t) = p.track_by_id_mut(bt) {
            t.name = match req.stage {
                StoryStageStyle::WhiteStudio => "White Studio Backdrop".to_string(),
                StoryStageStyle::DarkVoid => "Dark Void Backdrop".to_string(),
                StoryStageStyle::TransparentOverlay => unreachable!(),
            };
        }
        let rgba = match req.stage {
            StoryStageStyle::WhiteStudio => [0.94, 0.94, 0.94, 1.0],
            StoryStageStyle::DarkVoid => [0.0, 0.0, 0.0, 1.0],
            StoryStageStyle::TransparentOverlay => unreachable!(),
        };
        let bg_fx = solid_color_generator(rgba);
        let bg_info = MediaInfo::generated(Generator::Plugin(Box::new(bg_fx)), &p.settings);
        let bg_m = p.add_media(bg_info);
        if let Ok(ids) = p.insert_media(bg_m, req.start, Some(bt), None)
            && let Some(&bid) = ids.first()
        {
            let _ = p.set_clip_duration(bid, dur);
            if let Some(c) = p.clip_mut(bid) {
                if req.stage == StoryStageStyle::WhiteStudio {
                    let mut vparams = BTreeMap::new();
                    vparams.insert("amount".into(), num_param(vec![24.0]));
                    vparams.insert("soft".into(), num_param(vec![70.0]));
                    c.effects.push(Effect::plugin(PluginFx {
                        id: format!("{}LensVignette", bv_engine::plugins::PACK_PREFIX),
                        version: [1, 0],
                        name: "Lens Vignette (Studio)".to_string(),
                        params: vparams,
                    }));
                }
                if req.iris_wipe_in {
                    let wipe_len = Tick::from_seconds_f64(0.45).min(Tick(dur.0 / 2));
                    c.fade_in_at_least(wipe_len);
                    c.set_transition_plugin(false, Some(polygon_wipe_fx(8.0)), false);
                }
            }
            backdrop_track = Some(bt);
            backdrop_clip = Some(bid);
        }
    }

    let anim = req.animation.animation_name();
    let title_fx = titles_plugin_ext(TitlesOpts {
        text: &plain,
        font: &req.font,
        bold: default_bold_for_font(&req.font),
        size: req.size.clamp(12.0, 120.0),
        loc_y,
        color: base_rgba,
        styles: (!styles.is_empty()).then_some(styles),
        tracking: 0.0,
        animation: (!anim.is_empty()).then_some(anim),
        outline_width,
        shadow,
        bg_corner_radius: 0.42,
        bg_padding: 0.18,
    });
    let t_info = MediaInfo::generated(Generator::Plugin(Box::new(title_fx)), &p.settings);
    let t_m = p.add_media(t_info);
    let t_ids = p
        .insert_media(t_m, req.start, Some(text_track), None)
        .map_err(|e| format!("Could not insert story title: {e}"))?;
    let text_clip = *t_ids
        .first()
        .ok_or_else(|| "Story title clip was not created.".to_string())?;
    let _ = p.set_clip_duration(text_clip, dur);
    if req.iris_wipe_in && req.stage == StoryStageStyle::TransparentOverlay {
        if let Some(c) = p.clip_mut(text_clip) {
            let wipe_len = Tick::from_seconds_f64(0.45).min(Tick(dur.0 / 2));
            c.fade_in_at_least(wipe_len);
            c.set_transition_plugin(false, Some(polygon_wipe_fx(8.0)), false);
        }
    }

    Ok(StoryCardResult {
        text_track,
        text_clip,
        backdrop_track,
        backdrop_clip,
        inset_track,
        inset_clip,
    })
}

fn animated_polaroid_fx(
    dur: Tick,
    yaw0: f64,
    yaw1: f64,
    pitch: f64,
    roll0: f64,
    roll1: f64,
    scale: f64,
    offset_x: f64,
    offset_y0: f64,
    offset_y1: f64,
    shadow: f64,
) -> Effect {
    let mut params = BTreeMap::new();
    params.insert("border".into(), num_param(vec![5.0]));
    params.insert("bottomChin".into(), num_param(vec![18.0]));
    params.insert("paperColor".into(), num_param(vec![0.97, 0.96, 0.93]));
    params.insert(
        "yaw".into(),
        PluginParam {
            value: PluginValue::Num(vec![yaw0]),
            keys: vec![
                key_num(Tick::ZERO, vec![yaw0], KeyCurve::Smooth),
                key_num(dur, vec![yaw1], KeyCurve::Smooth),
            ],
        },
    );
    params.insert("pitch".into(), num_param(vec![pitch]));
    params.insert(
        "roll".into(),
        PluginParam {
            value: PluginValue::Num(vec![roll0]),
            keys: vec![
                key_num(Tick::ZERO, vec![roll0], KeyCurve::Smooth),
                key_num(dur, vec![roll1], KeyCurve::Smooth),
            ],
        },
    );
    params.insert("scale".into(), num_param(vec![scale]));
    params.insert("offsetX".into(), num_param(vec![offset_x]));
    params.insert(
        "offsetY".into(),
        PluginParam {
            value: PluginValue::Num(vec![offset_y0]),
            keys: vec![
                key_num(Tick::ZERO, vec![offset_y0], KeyCurve::Smooth),
                key_num(dur, vec![offset_y1], KeyCurve::Smooth),
            ],
        },
    );
    params.insert("shadow".into(), num_param(vec![shadow]));
    Effect::plugin(PluginFx {
        id: format!("{}PolaroidFrame", bv_engine::plugins::PACK_PREFIX),
        version: [1, 0],
        name: "Polaroid Frame".to_string(),
        params,
    })
}

/// Creates a floating 3D Polaroid hero card or 3-card 3D perspective shelf
/// over a Dark Void backdrop, with optional `{red:word}` top/bottom captions.
pub(crate) fn add_polaroid_showcase(
    p: &mut Project,
    req: &PolaroidShowcaseRequest,
) -> Result<PolaroidShowcaseResult, String> {
    if req.end <= req.start {
        return Err("End time must be after start time.".into());
    }
    if req.media.is_empty() {
        return Err("Provide 1 to 3 media IDs for the Polaroid showcase.".into());
    }
    let count = match req.layout {
        PolaroidLayout::HeroCard => 1,
        PolaroidLayout::Shelf3D => req.media.len().min(3),
    };
    for &mid in &req.media[..count] {
        if p.media(mid).is_none() {
            return Err(format!("Media {} does not exist.", mid.0));
        }
    }

    let dur = (req.end - req.start).max(p.min_clip_duration());
    let has_top = req
        .top_caption
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let has_bottom = req
        .bottom_caption
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());

    let mut insert_idx = 0usize;
    let mut caption_track = None;
    let mut caption_clips = Vec::new();
    if has_top || has_bottom {
        let ct = p.insert_track_at(TrackKind::Video, insert_idx);
        insert_idx += 1;
        if let Some(t) = p.track_by_id_mut(ct) {
            t.name = "Polaroid Captions".to_string();
        }
        caption_track = Some(ct);

        let mut place_caption = |proj: &mut Project, raw: &str, loc_y: f64, track: TrackId| {
            let (plain, styles) = parse_colored_markup(raw.trim(), "#F5F5F5");
            let fx = titles_plugin_ext(TitlesOpts {
                text: &plain,
                font: &req.font,
                bold: default_bold_for_font(&req.font),
                size: 32.0,
                loc_y,
                color: [0.96, 0.96, 0.96, 1.0],
                styles: (!styles.is_empty()).then_some(styles),
                tracking: 0.02,
                animation: Some("_Typewriter_Fade"),
                outline_width: 0.0,
                shadow: true,
                bg_corner_radius: 0.42,
                bg_padding: 0.16,
            });
            let info = MediaInfo::generated(Generator::Plugin(Box::new(fx)), &proj.settings);
            let m = proj.add_media(info);
            if let Ok(ids) = proj.insert_media(m, req.start, Some(track), None)
                && let Some(&cid) = ids.first()
            {
                let _ = proj.set_clip_duration(cid, dur);
                caption_clips.push(cid);
            }
        };

        if let Some(top) = req.top_caption.as_deref().filter(|s| !s.trim().is_empty()) {
            place_caption(p, top, 0.88, ct);
        }
        if let Some(bot) = req
            .bottom_caption
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            // Place bottom caption on a second caption track if top is also present so clips don't overlap on one track.
            let target_track = if has_top {
                let ct2 = p.insert_track_at(TrackKind::Video, insert_idx);
                insert_idx += 1;
                if let Some(t) = p.track_by_id_mut(ct2) {
                    t.name = "Polaroid Bottom Caption".to_string();
                }
                ct2
            } else {
                ct
            };
            place_caption(p, bot, 0.12, target_track);
        }
    }

    // Build card configs: (label, media_id, polaroid_fx).
    // In 3-card Shelf3D, put Center on top of Left & Right so it stands proudly in front!
    let mut cards: Vec<(&'static str, MediaId, Effect)> = Vec::new();
    match (req.layout, count) {
        (PolaroidLayout::HeroCard, _) | (PolaroidLayout::Shelf3D, 1) => {
            cards.push((
                "Polaroid Hero",
                req.media[0],
                animated_polaroid_fx(dur, -14.0, -6.0, 4.0, -4.5, -1.5, 70.0, 0.0, -2.0, 2.5, 70.0),
            ));
        }
        (PolaroidLayout::Shelf3D, 2) => {
            cards.push((
                "Polaroid Left",
                req.media[0],
                animated_polaroid_fx(dur, 18.0, 12.0, 3.0, -4.5, -2.5, 52.0, -34.0, -2.0, 2.0, 68.0),
            ));
            cards.push((
                "Polaroid Right",
                req.media[1],
                animated_polaroid_fx(dur, -18.0, -12.0, 3.0, 4.5, 2.5, 52.0, 34.0, 2.0, -2.0, 68.0),
            ));
        }
        (PolaroidLayout::Shelf3D, _) => {
            // Center on top, then Left, then Right.
            cards.push((
                "Polaroid Center Shelf",
                req.media[1],
                animated_polaroid_fx(dur, -3.0, 3.0, 2.0, 1.5, -1.0, 54.0, 0.0, 2.0, 5.0, 75.0),
            ));
            cards.push((
                "Polaroid Left Shelf",
                req.media[0],
                animated_polaroid_fx(dur, 24.0, 18.0, 3.0, -5.5, -3.5, 48.0, -52.0, -5.0, -2.0, 65.0),
            ));
            cards.push((
                "Polaroid Right Shelf",
                req.media[2],
                animated_polaroid_fx(dur, -24.0, -18.0, 3.0, 5.5, 3.5, 48.0, 52.0, -5.0, -2.0, 65.0),
            ));
        }
    }

    let mut card_tracks = Vec::with_capacity(cards.len());
    let mut card_clips = Vec::with_capacity(cards.len());
    for (label, mid, fx) in cards {
        let tid = p.insert_track_at(TrackKind::Video, insert_idx);
        insert_idx += 1;
        if let Some(t) = p.track_by_id_mut(tid) {
            t.name = label.to_string();
        }
        let ids = p
            .insert_media(mid, req.start, Some(tid), None)
            .map_err(|e| format!("Could not insert Polaroid clip: {e}"))?;
        let cid = *ids
            .first()
            .ok_or_else(|| "Polaroid clip was not created.".to_string())?;
        let _ = p.set_clip_duration(cid, dur);
        if let Some(c) = p.clip_mut(cid) {
            c.effects.push(fx);
        }
        card_tracks.push(tid);
        card_clips.push(cid);
    }

    // Dark Void backdrop underneath the Polaroid tracks.
    let backdrop_track = p.insert_track_at(TrackKind::Video, insert_idx);
    if let Some(t) = p.track_by_id_mut(backdrop_track) {
        t.name = "Polaroid Dark Void".to_string();
    }
    let bg_fx = solid_color_generator([0.02, 0.02, 0.03, 1.0]);
    let bg_info = MediaInfo::generated(Generator::Plugin(Box::new(bg_fx)), &p.settings);
    let bg_m = p.add_media(bg_info);
    if let Ok(ids) = p.insert_media(bg_m, req.start, Some(backdrop_track), None)
        && let Some(&bid) = ids.first()
    {
        let _ = p.set_clip_duration(bid, dur);
        if let Some(c) = p.clip_mut(bid) {
            let mut vparams = BTreeMap::new();
            vparams.insert("amount".into(), num_param(vec![34.0]));
            vparams.insert("soft".into(), num_param(vec![65.0]));
            c.effects.push(Effect::plugin(PluginFx {
                id: format!("{}LensVignette", bv_engine::plugins::PACK_PREFIX),
                version: [1, 0],
                name: "Lens Vignette".to_string(),
                params: vparams,
            }));
        }
    }

    Ok(PolaroidShowcaseResult {
        backdrop_track,
        card_tracks,
        card_clips,
        caption_track,
        caption_clips,
    })
}

/// Keyframes a smooth ease-in -> hold -> ease-out Pan/Crop punch-in zoom
/// callout onto target `(req.x, req.y)` (`-1.0..=1.0`, `zoom` e.g. `1.45`–`3.0`).
pub(crate) fn add_punch_zoom(p: &mut Project, req: &PunchZoomRequest) -> Result<usize, String> {
    if req.end <= req.start {
        return Err("End time must be after start time.".into());
    }
    let place = p
        .clip_place_in(req.clip_id)
        .ok_or_else(|| format!("Event {} has no video media.", req.clip_id.0))?;
    let (clip_start, clip_dur) = p
        .clip(req.clip_id)
        .map(|c| (c.start, c.duration))
        .ok_or_else(|| format!("Event {} does not exist.", req.clip_id.0))?;

    let rate = p.settings.frame_rate;
    let local_start = rate
        .snap_nearest(req.start - clip_start)
        .clamp(Tick::ZERO, clip_dur);
    let local_end = rate
        .snap_nearest(req.end - clip_start)
        .clamp(Tick::ZERO, clip_dur);
    if local_end <= local_start {
        return Err("Punch-zoom range [start, end] does not overlap the target event.".into());
    }

    let span = local_end - local_start;
    let ease = rate
        .snap_nearest(Tick::from_seconds_f64(req.ease_secs.clamp(0.05, 2.0)))
        .min(Tick(span.0 / 2));

    let mw = place.media[0].max(1.0);
    let mh = place.media[1].max(1.0);
    let zoom = req.zoom.clamp(1.05, 8.0);
    let x = req.x.clamp(-1.0, 1.0);
    let y = req.y.clamp(-1.0, 1.0);

    let full_key = |at: Tick| PanCropKey {
        at,
        curve: KeyCurve::Smooth,
        width: mw,
        height: mh,
        center: [mw * 0.5, mh * 0.5],
        angle: 0.0,
        pivot: [mw * 0.5, mh * 0.5],
        smoothness: 0.5,
        crop: [0.0; 4],
    };
    let zoomed_key = |at: Tick| {
        let center = [mw * (0.5 + x * 0.5), mh * (0.5 + y * 0.5)];
        PanCropKey {
            at,
            curve: KeyCurve::Smooth,
            width: mw / zoom,
            height: mh / zoom,
            center,
            angle: 0.0,
            pivot: center,
            smoothness: 0.5,
            crop: [0.0; 4],
        }
    };

    let t0 = local_start;
    let t1 = (local_start + ease).min(local_end);
    let t2 = (local_end - ease).max(t1);
    let t3 = local_end;

    let mut keyframes = vec![full_key(t0), zoomed_key(t1)];
    if t2 > t1 {
        keyframes.push(zoomed_key(t2));
    }
    if t3 > t2 {
        keyframes.push(full_key(t3));
    }

    let clip = p
        .clip_mut(req.clip_id)
        .ok_or_else(|| format!("Event {} does not exist.", req.clip_id.0))?;
    clip.pan_crop.ensure_size(place.media);
    let inserted = keyframes.len();
    for k in keyframes {
        let at = k.at;
        clip.pan_crop
            .set_at(at, k, place.media, (KeyCurve::Smooth, 0.5));
        if let Some(existing) = clip.pan_crop.keys.iter_mut().find(|ek| ek.at == at) {
            existing.curve = KeyCurve::Smooth;
            existing.smoothness = 0.5;
        }
    }

    Ok(inserted)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add_dummy_video_media(p: &mut Project, label: &str) -> MediaId {
        let fx = titles_plugin(label, "Arial", 24.0, 0.5, [1.0, 1.0, 1.0], None, 0.0);
        p.add_media(MediaInfo::generated(
            Generator::Plugin(Box::new(fx)),
            &p.settings,
        ))
    }

    #[test]
    fn parses_lrc_timestamps_and_plain_lines_on_markers() {
        let lrc = "[0:30.25] I just wanna Dance\n[0:32.50] Who's that Chick?\n";
        let lines = parse_lyric_script(lrc, &[], Tick::ZERO, 2.0);
        assert_eq!(lines.len(), 2);
        assert!((lines[0].start.as_seconds_f64() - 30.25).abs() < 1e-3);
        assert!((lines[0].end.as_seconds_f64() - 32.50).abs() < 1e-3);
        assert_eq!(lines[1].text, "Who's that Chick?");

        let markers = [Tick::from_seconds(10), Tick::from_seconds(12)];
        let plain = parse_lyric_script("Line One\nLine Two", &markers, Tick::ZERO, 1.5);
        assert_eq!(plain.len(), 2);
        assert_eq!(plain[0].start, Tick::from_seconds(10));
        assert_eq!(plain[0].end, Tick::from_seconds(12));
    }

    #[test]
    fn parse_colored_markup_handles_named_hex_pills_and_unicode() {
        let (plain, styles) = parse_colored_markup(
            "he {red:loves} ★ {green:500} {#FF44CC:stars} {pill:gold:HUGE}!",
            "#1A1A1A",
        );
        assert_eq!(plain, "he loves ★ 500 stars HUGE!");
        let lines: Vec<&str> = styles.lines().collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0], "3 8 color=#E62229;bold=1;");
        // "he loves ★ " = 11 chars (UTF-8 char count, not byte count!)
        assert_eq!(lines[1], "11 14 color=#22C55E;bold=1;");
        assert_eq!(lines[2], "15 20 color=#FF44CC;bold=1;");
        assert!(lines[3].starts_with("21 25 bg=#F5B700;"));
        assert!(lines[3].contains("bold=1;"));
    }

    #[test]
    fn karaoke_and_new_ae_lyric_styles_create_expected_tracks_and_animations() {
        let mut p = Project::default();
        let spec = LyricSequenceSpec {
            lines: vec![LyricLine {
                start: Tick::from_seconds(10),
                end: Tick::from_seconds(12),
                text: "Too hot for you".into(),
            }],
            style: LyricStyle::Karaoke,
            theme: MontageTheme::ToxicLime,
            font: "Impact".into(),
            bold: true,
            size: 36.0,
            location_y: 0.22,
            glow_amount: 80.0,
            aberration: 1.5,
        };
        let (tid, clips) = add_lyric_sequence(&mut p, &spec);
        assert_eq!(clips.len(), 4);
        let track = p.track(tid).unwrap();
        assert_eq!(track.effects.len(), 2); // SuperGlow + Aberration

        // Verify Karaoke uses per-run `color=` inside `styles` and v2 TitlesText.
        let first_clip = p.clip(clips[0]).unwrap();
        let media = p.media(first_clip.media).unwrap();
        if let bv_timeline::MediaSource::Generated(Generator::Plugin(fx)) = &media.source {
            assert_eq!(fx.version, [2, 0], "TitlesText must be v2 to avoid v1 upgrade scaling");
            let styles = match &fx.params["styles"].value {
                PluginValue::Text(s) => s.as_str(),
                _ => "",
            };
            assert!(styles.contains("color=#"), "styles: {styles}");
            assert!(styles.contains("bg=#"), "styles: {styles}");
        } else {
            panic!("expected generated TitlesText");
        }

        // WaveBounce uses clean neon glow (no heavy black outline/drop shadow blob).
        let mut wave_spec = spec.clone();
        wave_spec.style = LyricStyle::WaveBounce;
        wave_spec.theme = MontageTheme::EmberOrange;
        let (wtid, wclips) = add_lyric_sequence(&mut p, &wave_spec);
        assert_eq!(wclips.len(), 1);
        assert_eq!(p.track(wtid).unwrap().effects.len(), 2); // SuperGlow + Aberration

        // WideGhost creates both main track and translucent ghost echo track.
        let mut ghost_spec = spec;
        ghost_spec.style = LyricStyle::WideGhost;
        let (_gtid, gclips) = add_lyric_sequence(&mut p, &ghost_spec);
        assert_eq!(gclips.len(), 2);
    }

    #[test]
    fn pip_chorus_drop_supports_acid_bokeh_tilt_warp_and_shadow() {
        let mut p = Project::default();
        let vid_track = p.insert_track_at(TrackKind::Video, 0);
        let m = add_dummy_video_media(&mut p, "clip");
        let ids = p.insert_media(m, Tick::ZERO, Some(vid_track), None).unwrap();
        let _ = p.set_clip_duration(ids[0], Tick::from_seconds(20));

        let (bg_track, affected) = add_pip_chorus_drop(
            &mut p,
            &PipDropSpec {
                start: Tick::from_seconds(5),
                end: Tick::from_seconds(12),
                video_track: Some(vid_track),
                theme: MontageTheme::ToxicLime,
                scale: 0.72,
                entry_impact: Some(ImpactStyle::TileWhipHit),
                backdrop: PipBackdrop::AcidBokeh,
                tilt_deg: -10.0,
                curve_warp: true,
                drop_shadow: true,
            },
        )
        .unwrap();
        assert_eq!(affected.len(), 1);
        assert!(p.track_index(bg_track).unwrap() > p.track_index(vid_track).unwrap());
        let clip = p.clip(affected[0]).unwrap();
        // Fisheye + Vignette + PiP + DropShadow + TileWhipHit(3) = 7
        assert!(clip.effects.len() >= 7, "got {}", clip.effects.len());
    }

    #[test]
    fn beat_impacts_support_mid_clip_timestamp_and_high_velocity_ramp() {
        let mut p = Project::default();
        let vid_track = p.insert_track_at(TrackKind::Video, 0);
        let m = add_dummy_video_media(&mut p, "clip");
        let ids = p
            .insert_media(m, Tick::from_seconds(2), Some(vid_track), None)
            .unwrap();
        let cid = ids[0];
        let _ = p.set_clip_duration(cid, Tick::from_seconds(10));

        assert!(add_beat_impact(
            &mut p,
            cid,
            ImpactStyle::VelocityRamp,
            1.0,
            Some(Tick::from_seconds(5)),
        ));
        let env = p.clip(cid).unwrap().velocity().unwrap();
        assert!(env.points.iter().any(|pt| (pt.value - 4.5).abs() < 1e-3));
        assert!(env.points.iter().any(|pt| (pt.value - 0.35).abs() < 1e-3));

        assert!(add_beat_impact(
            &mut p,
            cid,
            ImpactStyle::EmberLetterbox,
            1.0,
            Some(Tick::from_seconds(6)),
        ));
        assert!(p.clip(cid).unwrap().effects.len() >= 2);
    }

    #[test]
    fn story_card_builds_white_studio_inset_and_iris_wipe() {
        let mut p = Project::default();
        let inset_m = add_dummy_video_media(&mut p, "gameplay");
        let res = add_story_card(
            &mut p,
            &StoryCardRequest {
                text: "he runs on {red:962} lines of {pill:gold:CODE}".into(),
                stage: StoryStageStyle::WhiteStudio,
                start: Tick::from_seconds(1),
                end: Tick::from_seconds(5),
                animation: StoryAnim::TypewriterFade,
                font: "Segoe UI".into(),
                size: 38.0,
                location_y: None,
                inset_media: Some(inset_m),
                inset_scale: 0.56,
                inset_y: None,
                iris_wipe_in: true,
            },
        )
        .unwrap();
        assert!(res.backdrop_track.is_some());
        assert!(res.inset_track.is_some());
        let bg = p.clip(res.backdrop_clip.unwrap()).unwrap();
        assert!(bg.transition_plugin(false).0.is_some());
        assert_eq!(
            bg.transition_plugin(false).0.unwrap().id,
            "org.regas.fx.PolygonWipe"
        );
    }

    #[test]
    fn polaroid_showcase_builds_3d_shelf_and_captions() {
        let mut p = Project::default();
        let m1 = add_dummy_video_media(&mut p, "shot1");
        let m2 = add_dummy_video_media(&mut p, "shot2");
        let m3 = add_dummy_video_media(&mut p, "shot3");
        let res = add_polaroid_showcase(
            &mut p,
            &PolaroidShowcaseRequest {
                media: vec![m1, m2, m3],
                start: Tick::from_seconds(0),
                end: Tick::from_seconds(4),
                layout: PolaroidLayout::Shelf3D,
                top_caption: Some("the {red:three} legends".into()),
                bottom_caption: Some("{gold:2026} archive".into()),
                font: "Segoe UI".into(),
            },
        )
        .unwrap();
        assert_eq!(res.card_clips.len(), 3);
        assert_eq!(res.caption_clips.len(), 2);
        for &cid in &res.card_clips {
            let clip = p.clip(cid).unwrap();
            assert_eq!(
                clip.effects[0].plugin.as_ref().unwrap().id,
                "org.regas.fx.PolaroidFrame"
            );
        }
    }

    #[test]
    fn punch_zoom_keyframes_pan_crop_cleanly() {
        let mut p = Project::default();
        let vid_track = p.insert_track_at(TrackKind::Video, 0);
        let m = add_dummy_video_media(&mut p, "clip");
        let ids = p.insert_media(m, Tick::ZERO, Some(vid_track), None).unwrap();
        let cid = ids[0];
        let _ = p.set_clip_duration(cid, Tick::from_seconds(10));

        let k_count = add_punch_zoom(
            &mut p,
            &PunchZoomRequest {
                clip_id: cid,
                start: Tick::from_seconds(2),
                end: Tick::from_seconds(5),
                zoom: 2.0,
                x: 0.25,
                y: -0.25,
                ease_secs: 0.3,
            },
        )
        .unwrap();
        assert_eq!(k_count, 4);
        let clip = p.clip(cid).unwrap();
        // Base 0.0s keyframe from ensure_size + 4 punch-zoom keyframes (2.0s, 2.3s, 4.7s, 5.0s).
        assert_eq!(clip.pan_crop.keys.len(), 5);
        let full_w = clip.pan_crop.keys[0].width;
        assert!((clip.pan_crop.keys[1].width - full_w).abs() < 1.0);
        assert!((clip.pan_crop.keys[2].width - full_w * 0.5).abs() < 1.0);
        assert!((clip.pan_crop.keys[3].width - full_w * 0.5).abs() < 1.0);
        assert!((clip.pan_crop.keys[4].width - full_w).abs() < 1.0);
    }

    #[test]
    fn apply_montage_look_replaces_existing_look_effects() {
        let mut p = Project::default();
        let vid_track = p.insert_track_at(TrackKind::Video, 0);
        apply_montage_look(&mut p, Some(vid_track), MontageLook::EmberOrange);
        assert_eq!(p.track(vid_track).unwrap().effects.len(), 1);
        apply_montage_look(&mut p, Some(vid_track), MontageLook::ToxicLime);
        assert_eq!(p.track(vid_track).unwrap().effects.len(), 1);
        assert_eq!(p.settings.resample, ResampleMode::FrameBlend);
    }
}
