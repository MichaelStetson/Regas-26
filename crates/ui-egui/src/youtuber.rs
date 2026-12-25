//! YouTuber Tools suite for Regas.
//!
//! Collects creator-focused workflows directly on top of Regas's timeline,
//! audio DSP, GPU effects, and background scanners:
//! - YouTube Chapters generator (description timestamps with clipboard copy)
//! - Auto Remove Silence (Jump Cut) with instant RMS threshold/padding preview
//! - Beat-Sync Montage Builder (sync video cuts to markers + crossfades + beat shake)
//! - YouTube Loudness Normalizer (-14 LUFS master bus calibration + safety limiter)
//! - 1-click Aspect Ratio switcher (16:9 YouTube, 4K, 9:16 Shorts/Reels/TikTok, 1:1)
//! - 1-click YouTube Voice Polish vocal FX chain
//! - 1-click Creator Text Overlays (Clean Title, Lower Third, Subscribe Callout, Caption)
//! - Built-in YouTube Thumbnail Studio

use std::collections::BTreeMap;

use bv_core::{FrameRate, Tick, TimeRange};
use bv_timeline::{
    ClipId, Effect, EffectKind, Generator, KeyCurve, MarkerId, MediaId, MediaInfo, PluginFx,
    PluginKey, PluginParam, PluginValue, Project, TrackKind,
};
use eframe::egui::{self, Color32, RichText, Stroke, vec2};

use crate::app::BananaApp;
use crate::i18n::tr;
use crate::montage_kit::{
    self, ImpactStyle, LyricSequenceSpec, LyricStyle, MontageLook, MontageTheme, PipBackdrop,
    PipDropSpec, PolaroidLayout, PolaroidShowcaseRequest, PunchZoomRequest, StoryAnim,
    StoryCardRequest, StoryStageStyle,
};
use crate::theme;
use crate::thumbnail_studio::ThumbnailStudio;

/// Open YouTuber Tools dialogs owned by `BananaApp`.
#[derive(Debug, Default)]
pub(crate) struct YouTuberState {
    pub(crate) chapters: Option<ChaptersDialog>,
    pub(crate) silence: Option<SilenceDialog>,
    pub(crate) montage: Option<MontageDialog>,
    pub(crate) loudness: Option<YouTubeLoudnessDialog>,
    pub(crate) lyrics: Option<LyricStudioDialog>,
    pub(crate) pip_drop: Option<PipDropDialog>,
    pub(crate) story_card: Option<StoryCardDialog>,
    pub(crate) polaroid: Option<PolaroidDialog>,
    pub(crate) punch_zoom: Option<PunchZoomDialog>,
    pub(crate) thumbnail: Option<ThumbnailStudio>,
}

#[derive(Debug)]
pub(crate) struct LyricStudioDialog {
    script: String,
    style: LyricStyle,
    theme: MontageTheme,
    font: String,
    size: f32,
    location_y: f32,
    glow_amount: f32,
    aberration: f32,
    line_secs: f32,
}

impl Default for LyricStudioDialog {
    fn default() -> LyricStudioDialog {
        LyricStudioDialog {
            script: "[0:00.0] I just wanna Dance\n[0:02.0] Too hot for you to leave her\n[0:04.0] Who's that Chick?".to_string(),
            style: LyricStyle::Karaoke,
            theme: MontageTheme::NeonMagenta,
            font: "Impact".to_string(),
            size: 36.0,
            location_y: 0.24,
            glow_amount: 78.0,
            aberration: 1.4,
            line_secs: 1.8,
        }
    }
}

#[derive(Debug)]
pub(crate) struct PipDropDialog {
    start_secs: f64,
    end_secs: f64,
    theme: MontageTheme,
    backdrop: PipBackdrop,
    scale: f32,
    tilt_deg: f32,
    curve_warp: bool,
    drop_shadow: bool,
    entry_impact: Option<ImpactStyle>,
}

impl PipDropDialog {
    fn from_project(app: &BananaApp) -> PipDropDialog {
        let (start_secs, end_secs) = if let Some(r) = app.project().loop_region {
            (r.start.as_seconds_f64(), r.end().as_seconds_f64())
        } else {
            let s = app.display_time().max(Tick::ZERO).as_seconds_f64();
            let max_end = app.project().duration().as_seconds_f64().max(s + 8.0);
            (s, (s + 10.0).min(max_end))
        };
        PipDropDialog {
            start_secs,
            end_secs: end_secs.max(start_secs + 1.0),
            theme: MontageTheme::NeonMagenta,
            backdrop: PipBackdrop::CosmicStars,
            scale: 0.72,
            tilt_deg: 0.0,
            curve_warp: false,
            drop_shadow: true,
            entry_impact: Some(ImpactStyle::Kaleidoscope),
        }
    }
}

#[derive(Debug)]
pub(crate) struct StoryCardDialog {
    text: String,
    stage: StoryStageStyle,
    animation: StoryAnim,
    font: String,
    size: f32,
    start_secs: f64,
    duration_secs: f64,
    inset_media: Option<MediaId>,
    inset_scale: f32,
    iris_wipe_in: bool,
}

impl StoryCardDialog {
    fn from_project(app: &BananaApp) -> StoryCardDialog {
        StoryCardDialog {
            text: "he just has {red:one} problem.".to_string(),
            stage: StoryStageStyle::WhiteStudio,
            animation: StoryAnim::TypewriterFade,
            font: "Segoe UI".to_string(),
            size: 40.0,
            start_secs: app.display_time().max(Tick::ZERO).as_seconds_f64(),
            duration_secs: 3.5,
            inset_media: None,
            inset_scale: 0.56,
            iris_wipe_in: false,
        }
    }
}

#[derive(Debug)]
pub(crate) struct PolaroidDialog {
    layout: PolaroidLayout,
    media_slots: [Option<MediaId>; 3],
    top_caption: String,
    bottom_caption: String,
    font: String,
    start_secs: f64,
    duration_secs: f64,
}

impl PolaroidDialog {
    fn from_project(app: &BananaApp) -> PolaroidDialog {
        let mut vids = app
            .project()
            .media
            .iter()
            .filter(|m| m.video.is_some())
            .map(|m| m.id);
        let slots = [vids.next(), vids.next(), vids.next()];
        PolaroidDialog {
            layout: if slots[1].is_some() {
                PolaroidLayout::Shelf3D
            } else {
                PolaroidLayout::HeroCard
            },
            media_slots: slots,
            top_caption: String::new(),
            bottom_caption: String::new(),
            font: "Segoe UI".to_string(),
            start_secs: app.display_time().max(Tick::ZERO).as_seconds_f64(),
            duration_secs: 4.0,
        }
    }
}

#[derive(Debug)]
pub(crate) struct PunchZoomDialog {
    start_secs: f64,
    end_secs: f64,
    zoom: f32,
    x: f32,
    y: f32,
    ease_secs: f32,
}

impl PunchZoomDialog {
    fn from_project(app: &BananaApp) -> PunchZoomDialog {
        let s = app.display_time().max(Tick::ZERO).as_seconds_f64();
        PunchZoomDialog {
            start_secs: s,
            end_secs: s + 2.5,
            zoom: 1.85,
            x: 0.0,
            y: 0.0,
            ease_secs: 0.28,
        }
    }
}

/// Format a timeline tick as a clean YouTube timestamp (`M:SS` or `H:MM:SS`).
pub(crate) fn format_timestamp(t: Tick) -> String {
    let total_secs = t.max(Tick::ZERO).as_seconds_f64().floor() as u64;
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Pure YouTube chapter entry formatting and compliance check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChapterReport {
    pub(crate) text: String,
    pub(crate) count: usize,
    pub(crate) warnings: Vec<String>,
}

pub(crate) fn build_youtube_chapters(
    project: &Project,
    include_regions: bool,
    auto_zero_intro: bool,
    intro_label: &str,
) -> ChapterReport {
    let mut entries: Vec<(Tick, String)> = project
        .markers
        .iter()
        .map(|m| {
            let label = m.name.trim();
            let name = if label.is_empty() {
                "Chapter".to_string()
            } else {
                label.to_string()
            };
            (m.time.max(Tick::ZERO), name)
        })
        .collect();
    if include_regions {
        for r in &project.regions {
            let label = r.name.trim();
            let name = if label.is_empty() {
                "Section".to_string()
            } else {
                label.to_string()
            };
            entries.push((r.range.start.max(Tick::ZERO), name));
        }
    }
    entries.sort_by_key(|(t, _)| *t);

    // Deduplicate entries that fall on the exact same whole second.
    let mut deduped: Vec<(u64, String)> = Vec::new();
    for (t, name) in entries {
        let sec = t.as_seconds_f64().floor() as u64;
        if deduped.last().is_some_and(|(s, _)| *s == sec) {
            continue;
        }
        deduped.push((sec, name));
    }

    if auto_zero_intro && !deduped.first().is_some_and(|(s, _)| *s == 0) {
        let intro = if intro_label.trim().is_empty() {
            "Intro".to_string()
        } else {
            intro_label.trim().to_string()
        };
        deduped.insert(0, (0, intro));
    }

    let mut warnings = Vec::new();
    if deduped.len() < 3 {
        warnings.push("YouTube requires at least 3 chapters to activate the chapter bar.".into());
    }
    if !deduped.first().is_some_and(|(s, _)| *s == 0) {
        warnings.push("First chapter must start at 0:00 for YouTube to enable chapters.".into());
    }
    for pair in deduped.windows(2) {
        if pair[1].0.saturating_sub(pair[0].0) < 10 {
            warnings.push(format!(
                "Chapters '{}' and '{}' are less than 10 seconds apart (YouTube minimum).",
                pair[0].1, pair[1].1
            ));
            break;
        }
    }

    let text = deduped
        .iter()
        .map(|(sec, name)| format!("{} {name}", format_timestamp(Tick::from_seconds(*sec as i64))))
        .collect::<Vec<_>>()
        .join("\n");
    ChapterReport {
        text,
        count: deduped.len(),
        warnings,
    }
}

#[derive(Debug)]
pub(crate) struct ChaptersDialog {
    include_regions: bool,
    auto_zero_intro: bool,
    intro_label: String,
    new_marker_name: String,
    copied: bool,
}

impl Default for ChaptersDialog {
    fn default() -> ChaptersDialog {
        ChaptersDialog {
            include_regions: true,
            auto_zero_intro: true,
            intro_label: "Intro".to_string(),
            new_marker_name: String::new(),
            copied: false,
        }
    }
}

#[derive(Debug)]
pub(crate) struct SilenceDialog {
    pub(crate) clip: ClipId,
    threshold_db: f32,
    min_silence_ms: u32,
    padding_ms: u32,
    ripple: bool,
    include_grouped: bool,
}

impl SilenceDialog {
    fn new(clip: ClipId) -> SilenceDialog {
        SilenceDialog {
            clip,
            threshold_db: -34.0,
            min_silence_ms: 450,
            padding_ms: 80,
            ripple: true,
            include_grouped: true,
        }
    }
}

#[derive(Debug)]
pub(crate) struct MontageDialog {
    beats_per_cut: usize,
    crossfade_ms: u32,
    from_cursor: bool,
    add_beat_shake: bool,
    shake_strength: f32,
}

impl Default for MontageDialog {
    fn default() -> MontageDialog {
        MontageDialog {
            beats_per_cut: 2,
            crossfade_ms: 80,
            from_cursor: false,
            add_beat_shake: true,
            shake_strength: 5.5,
        }
    }
}

#[derive(Debug)]
pub(crate) struct YouTubeLoudnessDialog {
    target_lufs: f64,
    add_limiter: bool,
    applied: bool,
}

impl Default for YouTubeLoudnessDialog {
    fn default() -> YouTubeLoudnessDialog {
        YouTubeLoudnessDialog {
            target_lufs: -14.0,
            add_limiter: true,
            applied: false,
        }
    }
}

/// Aspect ratio presets for 1-click switching between YouTube, Shorts, and Square.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AspectPreset {
    YouTube1080p60,
    YouTube4k60,
    Shorts1080x1920p60,
    Square1080p60,
}

impl AspectPreset {
    pub(crate) fn dims(self) -> (u32, u32) {
        match self {
            AspectPreset::YouTube1080p60 => (1920, 1080),
            AspectPreset::YouTube4k60 => (3840, 2160),
            AspectPreset::Shorts1080x1920p60 => (1080, 1920),
            AspectPreset::Square1080p60 => (1080, 1080),
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            AspectPreset::YouTube1080p60 => "16:9 YouTube (1920×1080 · 60 fps)",
            AspectPreset::YouTube4k60 => "16:9 YouTube 4K (3840×2160 · 60 fps)",
            AspectPreset::Shorts1080x1920p60 => "9:16 Shorts / Reels / TikTok (1080×1920 · 60 fps)",
            AspectPreset::Square1080p60 => "1:1 Square Social (1080×1080 · 60 fps)",
        }
    }
}

/// 1-click creator text overlay templates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CreatorTextKind {
    CleanTitle,
    LowerThird,
    SubscribeCallout,
    KineticCaption,
}

/// Pure beat-sync layout calculation: given sorted beat positions and clip count,
/// returns `(start, duration)` intervals for each synced clip.
pub(crate) fn compute_beat_sync_slots(
    beats: &[Tick],
    clip_count: usize,
    beats_per_cut: usize,
    crossfade: Tick,
    min_duration: Tick,
) -> Vec<(Tick, Tick)> {
    if clip_count == 0 || beats.len() < 2 {
        return Vec::new();
    }
    let step = beats_per_cut.max(1);
    let cuts: Vec<Tick> = beats.iter().step_by(step).copied().collect();
    if cuts.len() < 2 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(clip_count.min(cuts.len() - 1));
    for i in 0..clip_count.min(cuts.len() - 1) {
        let start = cuts[i];
        let next = cuts[i + 1];
        let mut dur = (next - start).max(min_duration);
        // Extend all cuts except the last by the crossfade overlap so Regas creates smooth overlaps.
        if i + 1 < clip_count.min(cuts.len() - 1) && crossfade > Tick::ZERO {
            dur += crossfade;
        }
        out.push((start, dur));
    }
    out
}

/// Builds a keyframed GPU `CameraShake` beat-impact effect that decays cleanly
/// from `strength` at clip start down to `0` over 220 ms.
fn beat_impact_shake_effect(strength: f32) -> Effect {
    let s = f64::from(strength.clamp(1.0, 16.0));
    let decay = Tick::from_seconds_f64(0.22);
    let key_param = |peak: f64| PluginParam {
        value: PluginValue::Num(vec![0.0]),
        keys: vec![
            PluginKey {
                at: Tick::ZERO,
                value: PluginValue::Num(vec![peak]),
                curve: KeyCurve::Smooth,
                handles: Vec::new(),
            },
            PluginKey {
                at: decay,
                value: PluginValue::Num(vec![0.0]),
                curve: KeyCurve::Smooth,
                handles: Vec::new(),
            },
        ],
    };
    let fixed = |v: f64| PluginParam {
        value: PluginValue::Num(vec![v]),
        keys: Vec::new(),
    };
    let mut params = BTreeMap::new();
    params.insert("style".into(), fixed(1.0)); // Blows
    params.insert("rate".into(), fixed(5.5));
    params.insert("moveX".into(), key_param(s));
    params.insert("moveY".into(), key_param(s * 0.85));
    params.insert("turn".into(), key_param(s * 0.45));
    params.insert("zoom".into(), key_param(s * 0.9));
    params.insert("rough".into(), fixed(55.0));
    params.insert("blur".into(), fixed(70.0));
    params.insert("scale".into(), fixed(106.0));
    Effect::plugin(PluginFx {
        id: format!("{}CameraShake", bv_engine::plugins::PACK_PREFIX),
        version: [1, 0],
        name: "Camera Shake (Beat Impact)".to_string(),
        params,
    })
}

/// Builds the 1-click YouTube Voice Polish audio FX chain.
pub(crate) fn youtube_voice_polish_chain() -> Vec<Effect> {
    // 1. High-Pass @ 80 Hz (cuts mic rumble / desk thumps).
    let mut hp = Effect::new(EffectKind::HighPass);
    hp.params = vec![80.0, 0.707];

    // 2. Compressor: -18 dB threshold, 3.5:1 ratio, 8 ms attack, 140 ms release, +3.5 dB makeup.
    let mut comp = Effect::new(EffectKind::Compressor);
    comp.params = vec![-18.0, 3.5, 8.0, 140.0, 3.5];

    // 3. 3-Band EQ: slight low warmth cleanup (-1 dB @ 120 Hz), vocal presence (+2.2 dB @ 3.2 kHz),
    //    crisp air (+1.5 dB @ 8 kHz).
    let mut eq = Effect::new(EffectKind::Eq3);
    eq.params = vec![-1.0, 120.0, 2.2, 3200.0, 1.2, 1.5, 8000.0];

    // 4. Safety Limiter: -1.0 dB ceiling, 50 ms release.
    let mut lim = Effect::new(EffectKind::Limiter);
    lim.params = vec![-1.0, 50.0];

    vec![hp, comp, eq, lim]
}

impl BananaApp {
    /// Opens the YouTube Chapters dialog.
    pub(crate) fn open_youtube_chapters(&mut self) {
        self.youtuber.chapters = Some(ChaptersDialog::default());
    }

    /// Opens the Auto Remove Silence (Jump Cut) dialog on the selected audio
    /// clip (or the first audio clip on the timeline).
    pub(crate) fn open_remove_silence(&mut self) {
        let clip = self
            .selection
            .iter()
            .copied()
            .find(|&id| {
                self.project()
                    .clip(id)
                    .and_then(|c| self.project().media(c.media).map(|m| (c, m)))
                    .is_some_and(|(c, m)| m.audio_stream(c.audio_stream).is_some())
            })
            .or_else(|| {
                self.project()
                    .clips()
                    .find(|(t, c)| {
                        t.kind == TrackKind::Audio
                            && self
                                .project()
                                .media(c.media)
                                .is_some_and(|m| m.audio_stream(c.audio_stream).is_some())
                    })
                    .map(|(_, c)| c.id)
            });
        let Some(id) = clip else {
            self.notify(tr("Select or place an audio clip first."));
            return;
        };
        if !self.engine.start_silence_scan(id) {
            self.notify(tr("Could not read audio from the selected clip."));
            return;
        }
        self.youtuber.silence = Some(SilenceDialog::new(id));
    }

    /// Opens the Beat-Sync Montage Builder dialog.
    pub(crate) fn open_montage_builder(&mut self) {
        self.youtuber.montage = Some(MontageDialog::default());
    }

    /// Opens the YouTube -14 LUFS Loudness Normalizer and starts scanning the project.
    pub(crate) fn open_youtube_loudness(&mut self) {
        if self.project().duration() <= Tick::ZERO {
            self.notify(tr("Timeline is empty — nothing to normalize."));
            return;
        }
        if !self.engine.start_loudness_scan(None) {
            self.notify(tr("Could not start loudness analysis."));
            return;
        }
        self.youtuber.loudness = Some(YouTubeLoudnessDialog::default());
    }

    /// Opens the built-in YouTube Thumbnail Studio captured from the current playhead frame.
    pub(crate) fn open_thumbnail_studio(&mut self, _ctx: &egui::Context) {
        match self
            .engine
            .snapshot(self.display_time(), [0.0, 0.0, 0.0, 1.0])
        {
            Some((w, h, rgba)) => {
                self.youtuber.thumbnail = Some(ThumbnailStudio::from_frame(w, h, rgba));
            }
            None => {
                self.report_error(tr("Could not capture current frame for Thumbnail Studio."));
            }
        }
    }

    /// Switches project resolution & frame rate to a creator aspect preset and
    /// automatically enables matching YouTube/Shorts preview safe zones.
    pub(crate) fn apply_aspect_preset(&mut self, preset: AspectPreset) {
        let (w, h) = preset.dims();
        self.modify(|p| {
            p.settings.width = w;
            p.settings.height = h;
            p.settings.frame_rate = FrameRate::FPS_60;
        });
        if h > w {
            self.preview.shorts_safe = true;
            self.preview.youtube_safe = false;
            self.preview.overlays = true;
        } else {
            self.preview.shorts_safe = false;
        }
        self.notify(trf!("Project switched to {}", preset.label()));
    }

    /// Applies the YouTube Voice Polish audio FX chain to selected audio clips,
    /// or to the selected audio track if no audio clip is selected.
    pub(crate) fn apply_voice_polish(&mut self) {
        let chain = youtube_voice_polish_chain();
        let selected_audio_clips: Vec<ClipId> = self
            .selection
            .iter()
            .copied()
            .filter(|&id| {
                self.project()
                    .clip_track(id)
                    .is_some_and(|t| t.kind == TrackKind::Audio)
            })
            .collect();
        if !selected_audio_clips.is_empty() {
            let n = selected_audio_clips.len();
            self.modify(|p| {
                for id in selected_audio_clips {
                    if let Some(c) = p.clip_mut(id) {
                        c.effects.extend(chain.clone());
                    }
                }
            });
            self.notify(trf!(
                "Applied YouTube Voice Polish to {} audio clip(s).",
                n
            ));
            return;
        }
        let track_id = self
            .selected_track
            .filter(|&id| {
                self.project()
                    .track(id)
                    .is_some_and(|t| t.kind == TrackKind::Audio)
            })
            .or_else(|| {
                self.project()
                    .tracks
                    .iter()
                    .find(|t| t.kind == TrackKind::Audio)
                    .map(|t| t.id)
            });
        let Some(tid) = track_id else {
            self.notify(tr("No audio track found to apply Voice Polish."));
            return;
        };
        self.modify(|p| {
            if let Some(t) = p.track_by_id_mut(tid) {
                t.effects.extend(chain);
            }
        });
        self.notify(tr("Applied YouTube Voice Polish to audio track."));
    }

    /// Inserts a ready-styled creator `Titles & Text` overlay at the playhead.
    pub(crate) fn insert_creator_text(&mut self, kind: CreatorTextKind) {
        let Some(Generator::Plugin(mut fx)) = crate::tabs::generators::titles_generator() else {
            self.report_error(tr("Titles & Text generator is unavailable."));
            return;
        };
        let num = |v: Vec<f64>| PluginParam {
            value: PluginValue::Num(v),
            keys: Vec::new(),
        };
        let txt = |s: &str| PluginParam {
            value: PluginValue::Text(s.to_string()),
            keys: Vec::new(),
        };
        let (label, dur_secs) = match kind {
            CreatorTextKind::CleanTitle => {
                fx.params.insert("text".into(), txt("Your Video Title"));
                fx.params.insert("font".into(), txt("Segoe UI"));
                fx.params.insert("size".into(), num(vec![42.0]));
                fx.params.insert("bold".into(), num(vec![1.0]));
                fx.params.insert("justification".into(), num(vec![1.0]));
                fx.params.insert("anchor".into(), num(vec![4.0]));
                fx.params.insert("location".into(), num(vec![0.5, 0.5]));
                fx.params
                    .insert("textColor".into(), num(vec![1.0, 1.0, 1.0, 1.0]));
                fx.params.insert("outlineWidth".into(), num(vec![4.0]));
                fx.params
                    .insert("outlineColor".into(), num(vec![0.0, 0.0, 0.0, 0.95]));
                fx.params.insert("shadowEnable".into(), num(vec![1.0]));
                fx.params.insert("shadowBlur".into(), num(vec![0.18]));
                ("Clean Title", 4.0)
            }
            CreatorTextKind::LowerThird => {
                fx.params
                    .insert("text".into(), txt("Creator Name\nSubscribe for more"));
                fx.params.insert("font".into(), txt("Segoe UI"));
                fx.params.insert("size".into(), num(vec![20.0]));
                fx.params.insert("bold".into(), num(vec![1.0]));
                fx.params.insert("justification".into(), num(vec![0.0]));
                fx.params.insert("anchor".into(), num(vec![6.0])); // Bottom Left
                fx.params.insert("location".into(), num(vec![0.07, 0.14]));
                fx.params
                    .insert("textColor".into(), num(vec![1.0, 1.0, 1.0, 1.0]));
                fx.params
                    .insert("background".into(), num(vec![0.06, 0.08, 0.12, 0.78]));
                fx.params.insert("fitBackgroundColor".into(), num(vec![1.0]));
                fx.params.insert("shadowEnable".into(), num(vec![1.0]));
                ("Lower Third", 5.0)
            }
            CreatorTextKind::SubscribeCallout => {
                fx.params
                    .insert("text".into(), txt("Like & Subscribe!"));
                fx.params.insert("font".into(), txt("Impact"));
                fx.params.insert("size".into(), num(vec![26.0]));
                fx.params.insert("bold".into(), num(vec![1.0]));
                fx.params.insert("justification".into(), num(vec![1.0]));
                fx.params.insert("anchor".into(), num(vec![7.0])); // Bottom Center
                fx.params.insert("location".into(), num(vec![0.5, 0.14]));
                fx.params
                    .insert("textColor".into(), num(vec![1.0, 1.0, 1.0, 1.0]));
                fx.params
                    .insert("background".into(), num(vec![0.88, 0.12, 0.16, 0.92]));
                fx.params.insert("fitBackgroundColor".into(), num(vec![1.0]));
                fx.params.insert("outlineWidth".into(), num(vec![2.0]));
                fx.params
                    .insert("outlineColor".into(), num(vec![0.0, 0.0, 0.0, 0.8]));
                fx.params.insert("shadowEnable".into(), num(vec![1.0]));
                ("Subscribe Callout", 4.0)
            }
            CreatorTextKind::KineticCaption => {
                fx.params.insert("text".into(), txt("Bold Caption Text"));
                fx.params.insert("font".into(), txt("Impact"));
                fx.params.insert("size".into(), num(vec![34.0]));
                fx.params.insert("bold".into(), num(vec![1.0]));
                fx.params.insert("justification".into(), num(vec![1.0]));
                fx.params.insert("anchor".into(), num(vec![4.0]));
                fx.params.insert("location".into(), num(vec![0.5, 0.25]));
                fx.params
                    .insert("textColor".into(), num(vec![1.0, 0.92, 0.22, 1.0]));
                fx.params.insert("outlineWidth".into(), num(vec![6.0]));
                fx.params
                    .insert("outlineColor".into(), num(vec![0.0, 0.0, 0.0, 1.0]));
                fx.params.insert("shadowEnable".into(), num(vec![1.0]));
                fx.params.insert("shadowOffsetY".into(), num(vec![0.08]));
                ("Kinetic Caption", 2.5)
            }
        };
        let at = self.display_time().max(Tick::ZERO);
        let dur = Tick::from_seconds_f64(dur_secs);
        let clip_id = self.modify(|p| {
            let track = p
                .tracks
                .iter()
                .find(|t| t.kind == TrackKind::Video)
                .map(|t| t.id)
                .unwrap_or_else(|| p.insert_track_at(TrackKind::Video, 0));
            let info = MediaInfo::generated(Generator::Plugin(fx), &p.settings);
            let m = p.add_media(info);
            let id = p
                .insert_media(m, at, Some(track), None)
                .ok()
                .and_then(|ids| ids.first().copied());
            if let Some(id) = id {
                let _ = p.set_clip_duration(id, dur.max(p.min_clip_duration()));
            }
            id
        });
        if let Some(id) = clip_id {
            self.selection.clear();
            self.selection.insert(id);
            self.notify(trf!("Inserted {} at playhead.", label));
        }
    }

    /// Draws all open YouTuber Tools floating dialogs.
    pub(crate) fn youtuber_windows(&mut self, ctx: &egui::Context) {
        self.chapters_window(ctx);
        self.silence_window(ctx);
        self.montage_window(ctx);
        self.youtube_loudness_window(ctx);
        self.lyric_studio_window(ctx);
        self.pip_drop_window(ctx);
        self.story_card_window(ctx);
        self.polaroid_window(ctx);
        self.punch_zoom_window(ctx);
        if let Some(mut studio) = self.youtuber.thumbnail.take() {
            if studio.show(ctx, self) {
                self.youtuber.thumbnail = Some(studio);
            }
        }
    }

    pub(crate) fn open_lyric_studio(&mut self) {
        self.youtuber.lyrics = Some(LyricStudioDialog::default());
    }

    pub(crate) fn open_pip_drop(&mut self) {
        self.youtuber.pip_drop = Some(PipDropDialog::from_project(self));
    }

    pub(crate) fn open_story_card_studio(&mut self) {
        self.youtuber.story_card = Some(StoryCardDialog::from_project(self));
    }

    pub(crate) fn open_polaroid_showcase(&mut self) {
        self.youtuber.polaroid = Some(PolaroidDialog::from_project(self));
    }

    pub(crate) fn open_punch_zoom(&mut self) {
        self.youtuber.punch_zoom = Some(PunchZoomDialog::from_project(self));
    }

    pub(crate) fn apply_beat_impact_action(&mut self, style: ImpactStyle) {
        let playhead = self.display_time();
        let mut targets: Vec<ClipId> = self
            .selection
            .iter()
            .copied()
            .filter(|&id| {
                self.project()
                    .clip_track(id)
                    .is_some_and(|t| t.kind == TrackKind::Video)
            })
            .collect();
        if targets.is_empty() {
            if let Some((_, c)) = self
                .project()
                .clips()
                .find(|(t, c)| t.kind == TrackKind::Video && playhead >= c.start && playhead <= c.end())
            {
                targets.push(c.id);
            }
        }
        if targets.is_empty() {
            self.notify(tr("Select a video clip or place the playhead over one first."));
            return;
        }
        let applied = self.modify(|p| {
            let mut n = 0usize;
            for &id in &targets {
                let mid_at = p
                    .clip(id)
                    .filter(|c| playhead > c.start && playhead < c.end())
                    .map(|_| playhead);
                if montage_kit::add_beat_impact(p, id, style, 1.0, mid_at) {
                    n += 1;
                }
            }
            n
        });
        self.notify(trf!("Applied {} to {} video clip(s).", style.label(), applied));
    }

    pub(crate) fn apply_montage_look_action(&mut self, look: MontageLook) {
        let track = self
            .selected_track
            .filter(|&id| {
                self.project()
                    .track(id)
                    .is_some_and(|t| t.kind == TrackKind::Video)
            })
            .or_else(|| {
                self.project()
                    .tracks
                    .iter()
                    .find(|t| t.kind == TrackKind::Video && !t.name.starts_with("Lyrics"))
                    .map(|t| t.id)
            });
        self.modify(|p| montage_kit::apply_montage_look(p, track, look));
        self.notify(trf!("Applied {} (Frame Blend enabled).", look.label()));
    }

    fn lyric_studio_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.youtuber.lyrics.take() else {
            return;
        };
        let mut open = true;
        let mut close = false;
        let mut insert = false;
        let markers: Vec<Tick> = self.project().markers.iter().map(|m| m.time).collect();
        let parsed = montage_kit::parse_lyric_script(
            &d.script,
            &markers,
            self.display_time().max(Tick::ZERO),
            f64::from(d.line_secs),
        );

        crate::floating::Window::new(tr("Kinetic & Karaoke Lyrics Studio"))
            .id(egui::Id::new("youtube-lyric-studio"))
            .open(&mut open)
            .default_size([520.0, 440.0])
            .collapsible(false)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(tr(
                        "Paste LRC timestamps ([0:30.2] I just wanna Dance) or plain lines (auto-synced to beat markers).",
                    ))
                    .size(12.0)
                    .color(theme::text_dim()),
                );
                ui.add_space(4.0);
                egui::ScrollArea::vertical()
                    .id_salt("lyric-script-scroll")
                    .max_height(140.0)
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut d.script)
                                .font(egui::TextStyle::Monospace)
                                .desired_width(f32::INFINITY)
                                .desired_rows(7),
                        );
                    });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(tr("Style:"));
                    egui::ComboBox::from_id_salt("lyric-style-box")
                        .selected_text(d.style.label())
                        .show_ui(ui, |ui| {
                            for s in LyricStyle::ALL {
                                ui.selectable_value(&mut d.style, s, s.label());
                            }
                        });
                    ui.label(tr("Theme:"));
                    egui::ComboBox::from_id_salt("lyric-theme-box")
                        .selected_text(d.theme.label())
                        .show_ui(ui, |ui| {
                            for th in MontageTheme::ALL {
                                ui.selectable_value(&mut d.theme, th, th.label());
                            }
                        });
                });
                ui.horizontal(|ui| {
                    ui.label(tr("Font:"));
                    ui.add(egui::TextEdit::singleline(&mut d.font).desired_width(150.0));
                    for quick in ["Press Start 2P", "Minecraftia", "Impact", "Segoe UI"] {
                        if ui.small_button(quick).clicked() {
                            d.font = quick.to_string();
                        }
                    }
                });
                ui.add(egui::Slider::new(&mut d.size, 16.0..=84.0).text(tr("Font Size")));
                ui.add(egui::Slider::new(&mut d.location_y, 0.08..=0.88).text(tr("Vertical Height")));
                ui.add(egui::Slider::new(&mut d.glow_amount, 0.0..=160.0).text(tr("Neon Super Glow")));
                ui.add(egui::Slider::new(&mut d.aberration, 0.0..=6.0).text(tr("RGB Chromatic Fringe")));
                ui.add(
                    egui::Slider::new(&mut d.line_secs, 0.5..=5.0)
                        .suffix(" s")
                        .text(tr("Default Line Duration")),
                );
                ui.separator();
                ui.label(
                    RichText::new(format!(
                        "Parsed {} lyric line(s) · creates a glowing top Lyrics track.",
                        parsed.len()
                    ))
                    .strong(),
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !parsed.is_empty(),
                            egui::Button::new(RichText::new(tr("Insert Glowing Lyrics Track")).strong()),
                        )
                        .clicked()
                    {
                        insert = true;
                    }
                    if ui.button(tr("Cancel")).clicked() {
                        close = true;
                    }
                });
            });

        if close {
            open = false;
        }
        if insert && !parsed.is_empty() {
            let spec = LyricSequenceSpec {
                lines: parsed,
                style: d.style,
                theme: d.theme,
                bold: montage_kit::default_bold_for_font(&d.font),
                font: d.font.clone(),
                size: f64::from(d.size),
                location_y: f64::from(d.location_y),
                glow_amount: f64::from(d.glow_amount),
                aberration: f64::from(d.aberration),
            };
            let (_, created) = self.modify(|p| montage_kit::add_lyric_sequence(p, &spec));
            self.notify(trf!(
                "Inserted {} glowing lyric event(s).",
                created.len()
            ));
            return;
        }
        if open {
            self.youtuber.lyrics = Some(d);
        }
    }

    fn pip_drop_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.youtuber.pip_drop.take() else {
            return;
        };
        let mut open = true;
        let mut close = false;
        let mut apply = false;

        crate::floating::Window::new(tr("PiP Chorus Drop (Animated Backdrop)"))
            .id(egui::Id::new("youtube-pip-drop"))
            .open(&mut open)
            .default_size([440.0, 350.0])
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(tr(
                        "Shrinks gameplay into a framed floating PiP card over an animated Cosmic Stars, Acid Bokeh, or Warp Streaks backdrop.",
                    ))
                    .size(12.0)
                    .color(theme::text_dim()),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(tr("Start (s):"));
                    ui.add(egui::DragValue::new(&mut d.start_secs).speed(0.1).range(0.0..=36000.0));
                    ui.label(tr("End (s):"));
                    ui.add(egui::DragValue::new(&mut d.end_secs).speed(0.1).range(0.1..=36000.0));
                });
                ui.horizontal(|ui| {
                    ui.label(tr("Backdrop:"));
                    egui::ComboBox::from_id_salt("pip-backdrop-box")
                        .selected_text(d.backdrop.label())
                        .show_ui(ui, |ui| {
                            for b in PipBackdrop::ALL {
                                ui.selectable_value(&mut d.backdrop, b, b.label());
                            }
                        });
                });
                ui.horizontal(|ui| {
                    ui.label(tr("Color Theme:"));
                    egui::ComboBox::from_id_salt("pip-theme-box")
                        .selected_text(d.theme.label())
                        .show_ui(ui, |ui| {
                            for th in MontageTheme::ALL {
                                ui.selectable_value(&mut d.theme, th, th.label());
                            }
                        });
                });
                ui.add(
                    egui::Slider::new(&mut d.scale, 0.45..=0.90)
                        .text(tr("PiP Box Scale")),
                );
                ui.add(
                    egui::Slider::new(&mut d.tilt_deg, -20.0..=20.0)
                        .suffix("°")
                        .text(tr("Animated Tilt")),
                );
                ui.horizontal(|ui| {
                    ui.checkbox(&mut d.curve_warp, tr("Curved Screen Warp (Fisheye)"));
                    ui.checkbox(&mut d.drop_shadow, tr("Drop Shadow"));
                });
                ui.horizontal(|ui| {
                    ui.label(tr("Drop Entry Hit:"));
                    let current_label = d.entry_impact.map_or("None", ImpactStyle::label);
                    egui::ComboBox::from_id_salt("pip-impact-box")
                        .selected_text(current_label)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut d.entry_impact, None, tr("None"));
                            for s in ImpactStyle::ALL {
                                ui.selectable_value(&mut d.entry_impact, Some(s), s.label());
                            }
                        });
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            d.end_secs > d.start_secs,
                            egui::Button::new(RichText::new(tr("Create PiP Chorus Drop")).strong()),
                        )
                        .clicked()
                    {
                        apply = true;
                    }
                    if ui.button(tr("Cancel")).clicked() {
                        close = true;
                    }
                });
            });

        if close {
            open = false;
        }
        if apply {
            let spec = PipDropSpec {
                start: Tick::from_seconds_f64(d.start_secs.max(0.0)),
                end: Tick::from_seconds_f64(d.end_secs.max(0.0)),
                video_track: None,
                theme: d.theme,
                scale: f64::from(d.scale),
                entry_impact: d.entry_impact,
                backdrop: d.backdrop,
                tilt_deg: f64::from(d.tilt_deg),
                curve_warp: d.curve_warp,
                drop_shadow: d.drop_shadow,
            };
            match self.modify(|p| montage_kit::add_pip_chorus_drop(p, &spec)) {
                Ok((_, affected)) => {
                    self.notify(trf!(
                        "Created {} PiP Chorus Drop ({} clip(s)).",
                        d.theme.label(),
                        affected.len()
                    ));
                    return;
                }
                Err(e) => self.report_error(e),
            }
        }
        if open {
            self.youtuber.pip_drop = Some(d);
        }
    }

    fn story_card_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.youtuber.story_card.take() else {
            return;
        };
        let mut open = true;
        let mut close = false;
        let mut insert = false;
        let media_choices: Vec<(MediaId, String)> = self
            .project()
            .media
            .iter()
            .filter(|m| m.video.is_some())
            .map(|m| (m.id, m.name.clone()))
            .collect();

        crate::floating::Window::new(tr("Storytelling / Documentary Card Studio"))
            .id(egui::Id::new("youtube-story-card-studio"))
            .open(&mut open)
            .default_size([500.0, 410.0])
            .collapsible(false)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(tr(
                        "Highlight words inline with {red:word}, {pink:word}, {green:word}, {gold:word}, {#RRGGBB:word}, or {pill:gold:BADGE}.",
                    ))
                    .size(12.0)
                    .color(theme::text_dim()),
                );
                ui.add_space(4.0);
                ui.add(
                    egui::TextEdit::multiline(&mut d.text)
                        .desired_width(f32::INFINITY)
                        .desired_rows(3),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(tr("Insert tag:")).size(11.5).color(theme::text_dim()));
                    for (label, snippet) in [
                        ("{red}", " {red:word}"),
                        ("{pink}", " {pink:word}"),
                        ("{green}", " {green:500}"),
                        ("{gold}", " {gold:word}"),
                        ("{cyan}", " {cyan:word}"),
                        ("{pill:gold}", " {pill:gold:HUGE}"),
                    ] {
                        if ui.small_button(label).clicked() {
                            d.text.push_str(snippet);
                        }
                    }
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(tr("Stage:"));
                    egui::ComboBox::from_id_salt("story-stage-box")
                        .selected_text(d.stage.label())
                        .show_ui(ui, |ui| {
                            for st in StoryStageStyle::ALL {
                                ui.selectable_value(&mut d.stage, st, st.label());
                            }
                        });
                    ui.label(tr("Animation:"));
                    egui::ComboBox::from_id_salt("story-anim-box")
                        .selected_text(d.animation.label())
                        .show_ui(ui, |ui| {
                            for an in StoryAnim::ALL {
                                ui.selectable_value(&mut d.animation, an, an.label());
                            }
                        });
                });
                ui.horizontal(|ui| {
                    ui.label(tr("Font:"));
                    ui.add(egui::TextEdit::singleline(&mut d.font).desired_width(140.0));
                    for quick in ["Segoe UI", "Montserrat", "Impact", "Arial"] {
                        if ui.small_button(quick).clicked() {
                            d.font = quick.to_string();
                        }
                    }
                });
                ui.add(egui::Slider::new(&mut d.size, 18.0..=84.0).text(tr("Font Size")));
                ui.horizontal(|ui| {
                    ui.label(tr("Start (s):"));
                    ui.add(egui::DragValue::new(&mut d.start_secs).speed(0.1).range(0.0..=36000.0));
                    ui.label(tr("Duration (s):"));
                    ui.add(egui::DragValue::new(&mut d.duration_secs).speed(0.1).range(0.3..=120.0));
                });
                ui.horizontal(|ui| {
                    ui.label(tr("Framed Gameplay Inset:"));
                    let selected_name = d
                        .inset_media
                        .and_then(|id| media_choices.iter().find(|(m, _)| *m == id))
                        .map_or("None", |(_, n)| n.as_str());
                    egui::ComboBox::from_id_salt("story-inset-box")
                        .selected_text(selected_name)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut d.inset_media, None, tr("None"));
                            for (mid, name) in &media_choices {
                                ui.selectable_value(&mut d.inset_media, Some(*mid), name);
                            }
                        });
                });
                if d.inset_media.is_some() {
                    ui.add(egui::Slider::new(&mut d.inset_scale, 0.30..=0.80).text(tr("Inset Scale")));
                }
                ui.checkbox(&mut d.iris_wipe_in, tr("Octagon Iris Portal Wipe Entrance"));
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !d.text.trim().is_empty() && d.duration_secs > 0.1,
                            egui::Button::new(RichText::new(tr("Insert Story Card")).strong()),
                        )
                        .clicked()
                    {
                        insert = true;
                    }
                    if ui.button(tr("Cancel")).clicked() {
                        close = true;
                    }
                });
            });

        if close {
            open = false;
        }
        if insert {
            let start = Tick::from_seconds_f64(d.start_secs.max(0.0));
            let end = Tick::from_seconds_f64((d.start_secs + d.duration_secs).max(0.2));
            let req = StoryCardRequest {
                text: d.text.clone(),
                stage: d.stage,
                start,
                end,
                animation: d.animation,
                font: d.font.clone(),
                size: f64::from(d.size),
                location_y: None,
                inset_media: d.inset_media,
                inset_scale: f64::from(d.inset_scale),
                inset_y: None,
                iris_wipe_in: d.iris_wipe_in,
            };
            match self.modify(|p| montage_kit::add_story_card(p, &req)) {
                Ok(_) => {
                    self.notify(trf!("Inserted {} story card.", d.stage.label()));
                    return;
                }
                Err(e) => self.report_error(e),
            }
        }
        if open {
            self.youtuber.story_card = Some(d);
        }
    }

    fn polaroid_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.youtuber.polaroid.take() else {
            return;
        };
        let mut open = true;
        let mut close = false;
        let mut insert = false;
        let media_choices: Vec<(MediaId, String)> = self
            .project()
            .media
            .iter()
            .filter(|m| m.video.is_some())
            .map(|m| (m.id, m.name.clone()))
            .collect();

        let slot_count = match d.layout {
            PolaroidLayout::HeroCard => 1,
            PolaroidLayout::Shelf3D => 3,
        };
        let chosen: Vec<MediaId> = d.media_slots[..slot_count]
            .iter()
            .filter_map(|m| *m)
            .collect();

        crate::floating::Window::new(tr("3D Polaroid Showcase"))
            .id(egui::Id::new("youtube-polaroid-showcase"))
            .open(&mut open)
            .default_size([460.0, 360.0])
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(tr(
                        "Builds floating 3D Polaroid card(s) with smooth perspective drift over a dark studio void.",
                    ))
                    .size(12.0)
                    .color(theme::text_dim()),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(tr("Layout:"));
                    egui::ComboBox::from_id_salt("polaroid-layout-box")
                        .selected_text(d.layout.label())
                        .show_ui(ui, |ui| {
                            for l in PolaroidLayout::ALL {
                                ui.selectable_value(&mut d.layout, l, l.label());
                            }
                        });
                });
                ui.add_space(4.0);
                let labels = ["Card 1 (Left / Hero):", "Card 2 (Center):", "Card 3 (Right):"];
                for i in 0..slot_count {
                    ui.horizontal(|ui| {
                        ui.label(tr(labels[i]));
                        let selected = d.media_slots[i]
                            .and_then(|id| media_choices.iter().find(|(m, _)| *m == id))
                            .map_or("None", |(_, n)| n.as_str());
                        egui::ComboBox::from_id_salt(("polaroid-slot", i))
                            .selected_text(selected)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut d.media_slots[i], None, tr("None"));
                                for (mid, name) in &media_choices {
                                    ui.selectable_value(&mut d.media_slots[i], Some(*mid), name);
                                }
                            });
                    });
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(tr("Top Caption:"));
                    ui.add(
                        egui::TextEdit::singleline(&mut d.top_caption)
                            .hint_text(tr("Optional ({red:word} supported)"))
                            .desired_width(280.0),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label(tr("Bottom Caption:"));
                    ui.add(
                        egui::TextEdit::singleline(&mut d.bottom_caption)
                            .hint_text(tr("Optional ({gold:word} supported)"))
                            .desired_width(264.0),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label(tr("Start (s):"));
                    ui.add(egui::DragValue::new(&mut d.start_secs).speed(0.1).range(0.0..=36000.0));
                    ui.label(tr("Duration (s):"));
                    ui.add(egui::DragValue::new(&mut d.duration_secs).speed(0.1).range(0.3..=120.0));
                });
                ui.separator();
                if media_choices.is_empty() {
                    ui.label(
                        RichText::new(tr("Import at least one video or image into Project Media first."))
                            .color(Color32::from_rgb(255, 195, 95)),
                    );
                }
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !chosen.is_empty() && d.duration_secs > 0.1,
                            egui::Button::new(RichText::new(tr("Create 3D Polaroid Showcase")).strong()),
                        )
                        .clicked()
                    {
                        insert = true;
                    }
                    if ui.button(tr("Cancel")).clicked() {
                        close = true;
                    }
                });
            });

        if close {
            open = false;
        }
        if insert && !chosen.is_empty() {
            let req = PolaroidShowcaseRequest {
                media: chosen,
                start: Tick::from_seconds_f64(d.start_secs.max(0.0)),
                end: Tick::from_seconds_f64((d.start_secs + d.duration_secs).max(0.2)),
                layout: d.layout,
                top_caption: (!d.top_caption.trim().is_empty()).then(|| d.top_caption.clone()),
                bottom_caption: (!d.bottom_caption.trim().is_empty())
                    .then(|| d.bottom_caption.clone()),
                font: d.font.clone(),
            };
            match self.modify(|p| montage_kit::add_polaroid_showcase(p, &req)) {
                Ok(res) => {
                    self.notify(trf!(
                        "Created 3D Polaroid Showcase ({} card(s)).",
                        res.card_clips.len()
                    ));
                    return;
                }
                Err(e) => self.report_error(e),
            }
        }
        if open {
            self.youtuber.polaroid = Some(d);
        }
    }

    fn punch_zoom_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.youtuber.punch_zoom.take() else {
            return;
        };
        let mut open = true;
        let mut close = false;
        let mut apply = false;

        let target_clip = self
            .selection
            .iter()
            .copied()
            .find(|&id| {
                self.project()
                    .clip_track(id)
                    .is_some_and(|t| t.kind == TrackKind::Video)
            })
            .or_else(|| {
                let at = self.display_time();
                self.project()
                    .clips()
                    .find(|(t, c)| t.kind == TrackKind::Video && at >= c.start && at <= c.end())
                    .map(|(_, c)| c.id)
            });

        crate::floating::Window::new(tr("Punch-In Zoom Callout"))
            .id(egui::Id::new("youtube-punch-zoom"))
            .open(&mut open)
            .default_size([400.0, 270.0])
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(tr(
                        "Keyframes a smooth ease-in -> hold -> ease-out Pan/Crop zoom onto a target point on the selected video clip.",
                    ))
                    .size(12.0)
                    .color(theme::text_dim()),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(tr("Start (s):"));
                    ui.add(egui::DragValue::new(&mut d.start_secs).speed(0.1).range(0.0..=36000.0));
                    ui.label(tr("End (s):"));
                    ui.add(egui::DragValue::new(&mut d.end_secs).speed(0.1).range(0.1..=36000.0));
                });
                ui.add(egui::Slider::new(&mut d.zoom, 1.1..=4.0).suffix("x").text(tr("Zoom Factor")));
                ui.add(egui::Slider::new(&mut d.x, -1.0..=1.0).text(tr("Target X (-1 Left .. +1 Right)")));
                ui.add(egui::Slider::new(&mut d.y, -1.0..=1.0).text(tr("Target Y (-1 Top .. +1 Bottom)")));
                ui.add(egui::Slider::new(&mut d.ease_secs, 0.05..=1.5).suffix(" s").text(tr("Ease Duration")));
                if target_clip.is_none() {
                    ui.label(
                        RichText::new(tr("Select a video event or move playhead over one first."))
                            .color(Color32::from_rgb(255, 195, 95)),
                    );
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            target_clip.is_some() && d.end_secs > d.start_secs,
                            egui::Button::new(RichText::new(tr("Apply Punch-In Zoom")).strong()),
                        )
                        .clicked()
                    {
                        apply = true;
                    }
                    if ui.button(tr("Cancel")).clicked() {
                        close = true;
                    }
                });
            });

        if close {
            open = false;
        }
        if apply
            && let Some(cid) = target_clip
        {
            let req = PunchZoomRequest {
                clip_id: cid,
                start: Tick::from_seconds_f64(d.start_secs.max(0.0)),
                end: Tick::from_seconds_f64(d.end_secs.max(0.0)),
                zoom: f64::from(d.zoom),
                x: f64::from(d.x),
                y: f64::from(d.y),
                ease_secs: f64::from(d.ease_secs),
            };
            match self.modify(|p| montage_kit::add_punch_zoom(p, &req)) {
                Ok(n) => {
                    self.notify(trf!("Applied Punch-In Zoom ({} Pan/Crop keyframes).", n));
                    return;
                }
                Err(e) => self.report_error(e),
            }
        }
        if open {
            self.youtuber.punch_zoom = Some(d);
        }
    }

    fn chapters_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.youtuber.chapters.take() else {
            return;
        };
        let mut open = true;
        let mut add_here: Option<String> = None;
        let mut renames: Vec<(MarkerId, String)> = Vec::new();
        let mut remove_id: Option<MarkerId> = None;
        let mut copy_text: Option<String> = None;
        let mut save_text: Option<String> = None;

        let report = build_youtube_chapters(
            self.project(),
            d.include_regions,
            d.auto_zero_intro,
            &d.intro_label,
        );
        let markers_snapshot: Vec<(MarkerId, Tick, String)> = self
            .project()
            .markers
            .iter()
            .map(|m| (m.id, m.time, m.name.clone()))
            .collect();
        let playhead = self.display_time();

        crate::floating::Window::new(tr("YouTube Chapters Generator"))
            .id(egui::Id::new("youtube-chapters-dialog"))
            .open(&mut open)
            .default_size([480.0, 440.0])
            .collapsible(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(tr("Add chapter at playhead"));
                    ui.label(
                        RichText::new(format_timestamp(playhead))
                            .monospace()
                            .strong()
                            .color(theme::banana()),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut d.new_marker_name)
                            .hint_text(tr("Chapter title…"))
                            .desired_width(160.0),
                    );
                    if ui.button(tr("+ Add")).clicked() {
                        add_here = Some(d.new_marker_name.trim().to_string());
                        d.new_marker_name.clear();
                    }
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.checkbox(&mut d.auto_zero_intro, tr("Auto-add 0:00"));
                    if d.auto_zero_intro {
                        ui.add(
                            egui::TextEdit::singleline(&mut d.intro_label).desired_width(90.0),
                        );
                    }
                    ui.checkbox(&mut d.include_regions, tr("Include regions"));
                });

                if !markers_snapshot.is_empty() {
                    ui.separator();
                    ui.label(RichText::new(tr("Timeline Markers")).strong());
                    egui::ScrollArea::vertical()
                        .id_salt("yt-chapters-markers")
                        .max_height(120.0)
                        .show(ui, |ui| {
                            for (id, t, mut name) in markers_snapshot {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(format_timestamp(t))
                                            .monospace()
                                            .color(theme::text_dim()),
                                    );
                                    let resp = ui.add(
                                        egui::TextEdit::singleline(&mut name)
                                            .desired_width(260.0),
                                    );
                                    if resp.changed() {
                                        renames.push((id, name));
                                    }
                                    if ui.small_button("×").on_hover_text(tr("Remove marker")).clicked() {
                                        remove_id = Some(id);
                                    }
                                });
                            }
                        });
                }

                ui.separator();
                ui.label(RichText::new(tr("YouTube Description Output")).strong());
                let mut preview = report.text.clone();
                egui::ScrollArea::vertical()
                    .id_salt("yt-chapters-preview")
                    .max_height(130.0)
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut preview)
                                .font(egui::TextStyle::Monospace)
                                .desired_width(f32::INFINITY)
                                .desired_rows(6)
                                .interactive(false),
                        );
                    });

                for w in &report.warnings {
                    ui.label(
                        RichText::new(format!("⚠ {w}"))
                            .size(11.5)
                            .color(Color32::from_rgb(255, 195, 95)),
                    );
                }

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !report.text.is_empty(),
                            egui::Button::new(RichText::new(tr("Copy for YouTube")).strong()),
                        )
                        .clicked()
                    {
                        copy_text = Some(report.text.clone());
                        d.copied = true;
                    }
                    if ui
                        .add_enabled(!report.text.is_empty(), egui::Button::new(tr("Save .txt…")))
                        .clicked()
                    {
                        save_text = Some(report.text.clone());
                    }
                    if d.copied {
                        ui.label(
                            RichText::new(tr("Copied!"))
                                .color(Color32::from_rgb(120, 225, 150)),
                        );
                    }
                });
            });

        if let Some(title) = add_here {
            let label = if title.is_empty() {
                format!("Chapter {}", self.project().markers.len() + 1)
            } else {
                title
            };
            self.modify(|p| {
                let id = p.add_marker(playhead);
                p.rename_marker(id, label);
            });
            d.copied = false;
        }
        if !renames.is_empty() {
            self.modify(|p| {
                for (id, name) in renames {
                    p.rename_marker(id, name);
                }
            });
            d.copied = false;
        }
        if let Some(id) = remove_id {
            self.modify(|p| p.remove_marker(id));
            d.copied = false;
        }
        if let Some(text) = copy_text {
            self.to_clipboard = Some(text);
            self.notify(tr("YouTube chapters copied to clipboard."));
        }
        if let Some(text) = save_text
            && let Some(path) = rfd::FileDialog::new()
                .set_title(crate::i18n::os_text(tr("Save YouTube Chapters")))
                .add_filter(crate::i18n::os_text(tr("Text")), &["txt"])
                .set_file_name("youtube_chapters.txt")
                .save_file()
        {
            match std::fs::write(&path, text) {
                Ok(()) => self.notify(trf!("Chapters saved to {}", path.display())),
                Err(e) => self.report_save_error(&path, &e),
            }
        }
        if open {
            self.youtuber.chapters = Some(d);
        }
    }

    fn silence_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.youtuber.silence.take() else {
            return;
        };
        let progress = self.engine.silence_progress();
        let mut open = true;
        let mut close = false;
        let mut apply_cuts: Option<Vec<TimeRange>> = None;

        crate::floating::Window::new(tr("Auto Remove Silence (Jump Cut)"))
            .id(egui::Id::new("youtube-silence-dialog"))
            .open(&mut open)
            .default_size([440.0, 320.0])
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                let Some(p) = progress.as_ref() else {
                    ui.label(tr("No audio scan active."));
                    return;
                };
                if !p.finished {
                    ui.label(tr("Scanning audio loudness envelope…"));
                    ui.add(
                        egui::ProgressBar::new((p.done / p.total.max(1e-6)) as f32)
                            .desired_width(380.0)
                            .show_percentage(),
                    );
                    ctx.request_repaint();
                    return;
                }
                if let Some(err) = &p.error {
                    ui.label(
                        RichText::new(trf!("Could not scan audio: {}", err))
                            .color(Color32::from_rgb(255, 130, 130)),
                    );
                    return;
                }

                let cuts = bv_engine::find_silence_ranges(
                    &p.rms_db,
                    p.hop_ms,
                    d.threshold_db,
                    d.min_silence_ms,
                    d.padding_ms,
                    p.clip_start,
                    p.clip_duration,
                );
                let cut_secs: f64 = cuts.iter().map(|r| r.duration.as_seconds_f64()).sum();
                let total_secs = p.clip_duration.as_seconds_f64().max(1e-6);
                let saved_pct = (cut_secs / total_secs * 100.0).clamp(0.0, 100.0);

                ui.add(
                    egui::Slider::new(&mut d.threshold_db, -60.0..=-10.0)
                        .suffix(" dB")
                        .text(tr("Silence Threshold")),
                );
                ui.add(
                    egui::Slider::new(&mut d.min_silence_ms, 150..=2000)
                        .suffix(" ms")
                        .text(tr("Min Silence Length")),
                );
                ui.add(
                    egui::Slider::new(&mut d.padding_ms, 0..=300)
                        .suffix(" ms")
                        .text(tr("Speech Padding")),
                );
                ui.checkbox(&mut d.ripple, tr("Ripple delete (close silent gaps)"));
                ui.checkbox(
                    &mut d.include_grouped,
                    tr("Cut linked video & audio together"),
                );

                // Visual bar showing kept speech (green) vs silent cuts (red).
                ui.add_space(6.0);
                let (bar, _) =
                    ui.allocate_exact_size(vec2(ui.available_width().max(320.0), 26.0), egui::Sense::hover());
                let painter = ui.painter();
                painter.rect_filled(bar, 3.0, Color32::from_rgb(46, 135, 86));
                for r in &cuts {
                    let u0 = ((r.start - p.clip_start).as_seconds_f64() / total_secs).clamp(0.0, 1.0)
                        as f32;
                    let u1 = ((r.end() - p.clip_start).as_seconds_f64() / total_secs).clamp(0.0, 1.0)
                        as f32;
                    let cut_rect = egui::Rect::from_min_max(
                        egui::pos2(bar.left() + bar.width() * u0, bar.top()),
                        egui::pos2(bar.left() + bar.width() * u1, bar.bottom()),
                    );
                    painter.rect_filled(cut_rect, 0.0, Color32::from_rgb(195, 56, 56));
                }
                painter.rect_stroke(
                    bar,
                    3.0,
                    Stroke::new(1.0, theme::separator()),
                    egui::StrokeKind::Inside,
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!(
                        "{} silent gaps · removes {:.1}s ({:.0}% shorter · new length {})",
                        cuts.len(),
                        cut_secs,
                        saved_pct,
                        format_timestamp(Tick::from_seconds_f64((total_secs - cut_secs).max(0.0)))
                    ))
                    .strong(),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !cuts.is_empty(),
                            egui::Button::new(RichText::new(tr("Apply Jump Cuts")).strong()),
                        )
                        .clicked()
                    {
                        apply_cuts = Some(cuts);
                    }
                    if ui.button(tr("Cancel")).clicked() {
                        close = true;
                    }
                });
            });

        if close {
            open = false;
        }
        if let Some(cuts) = apply_cuts {
            let clip_id = d.clip;
            let ripple = d.ripple;
            let grouped = d.include_grouped;
            let count = cuts.len();
            self.modify(|p| {
                // Collect every split point (sorted descending so earlier splits never shift later clip IDs).
                let mut split_points: Vec<Tick> = Vec::with_capacity(cuts.len() * 2);
                for r in &cuts {
                    split_points.push(r.start);
                    split_points.push(r.end());
                }
                split_points.sort();
                split_points.dedup();

                // Find the target audio track (and optional linked group) before splitting.
                let track_id = p.clip_track(clip_id).map(|t| t.id);
                let Some(track_id) = track_id else {
                    return;
                };
                for &pt in &split_points {
                    // Find whichever piece on `track_id` currently spans `pt`.
                    let hit = p
                        .track(track_id)
                        .and_then(|t| t.clips.iter().find(|c| pt > c.start && pt < c.end()))
                        .map(|c| c.id);
                    if let Some(id) = hit {
                        let _ = p.split(id, pt);
                    }
                }
                // Identify the silent sub-clips whose midpoints fall inside any cut range.
                let silent_ids: Vec<ClipId> = p
                    .track(track_id)
                    .map(|t| {
                        t.clips
                            .iter()
                            .filter(|c| {
                                let mid = c.start + Tick(c.duration.0 / 2);
                                cuts.iter().any(|r| mid >= r.start && mid <= r.end())
                            })
                            .map(|c| c.id)
                            .collect()
                    })
                    .unwrap_or_default();
                if !silent_ids.is_empty() {
                    let _ = p.delete_events(&silent_ids, ripple, grouped);
                }
            });
            self.engine.cancel_silence_scan();
            self.notify(trf!("Removed {} silent gap(s).", count));
            return;
        }

        if open {
            self.youtuber.silence = Some(d);
        } else {
            self.engine.cancel_silence_scan();
        }
    }

    fn montage_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.youtuber.montage.take() else {
            return;
        };
        let mut open = true;
        let mut close = false;
        let mut apply = false;

        let cursor = self.display_time();
        let beats: Vec<Tick> = self
            .project()
            .markers
            .iter()
            .map(|m| m.time)
            .filter(|&t| !d.from_cursor || t >= cursor)
            .collect();
        let video_clips = self.montage_target_clips();
        let preview_slots = compute_beat_sync_slots(
            &beats,
            video_clips.len(),
            d.beats_per_cut,
            Tick::from_seconds_f64(f64::from(d.crossfade_ms) / 1000.0),
            self.project().min_clip_duration(),
        );

        crate::floating::Window::new(tr("Beat-Sync Montage Builder"))
            .id(egui::Id::new("youtube-montage-dialog"))
            .open(&mut open)
            .default_size([410.0, 280.0])
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(tr(
                        "Aligns selected video clips (or the top video track) onto project beat markers.",
                    ))
                    .size(12.0)
                    .color(theme::text_dim()),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(tr("Beats per cut:"));
                    for n in [1usize, 2, 4, 8] {
                        ui.selectable_value(&mut d.beats_per_cut, n, format!("{n}"));
                    }
                });
                ui.add(
                    egui::Slider::new(&mut d.crossfade_ms, 0..=300)
                        .suffix(" ms")
                        .text(tr("Crossfade Overlap")),
                );
                ui.checkbox(&mut d.from_cursor, tr("Start from playhead cursor"));
                ui.checkbox(
                    &mut d.add_beat_shake,
                    tr("Add GPU Beat Impact Shake on each cut"),
                );
                if d.add_beat_shake {
                    ui.add(
                        egui::Slider::new(&mut d.shake_strength, 2.0..=12.0)
                            .text(tr("Shake Intensity")),
                    );
                }
                ui.separator();
                if beats.len() < 2 {
                    ui.label(
                        RichText::new(tr(
                            "Need at least 2 markers. Run Beat Detection on your music track or press M to place markers first.",
                        ))
                        .color(Color32::from_rgb(255, 195, 95)),
                    );
                } else if video_clips.is_empty() {
                    ui.label(
                        RichText::new(tr("Place or select video clips on a video track first."))
                            .color(Color32::from_rgb(255, 195, 95)),
                    );
                } else {
                    ui.label(
                        RichText::new(format!(
                            "Ready: syncing {} clip(s) across {} markers ({} beat slots).",
                            preview_slots.len(),
                            beats.len(),
                            preview_slots.len()
                        ))
                        .strong(),
                    );
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !preview_slots.is_empty(),
                            egui::Button::new(RichText::new(tr("Sync Clips to Beats")).strong()),
                        )
                        .clicked()
                    {
                        apply = true;
                    }
                    if ui.button(tr("Cancel")).clicked() {
                        close = true;
                    }
                });
            });

        if close {
            open = false;
        }
        if apply {
            let shake = d.add_beat_shake.then(|| beat_impact_shake_effect(d.shake_strength));
            let n = preview_slots.len();
            self.modify(|p| {
                let min_dur = p.min_clip_duration();
                for (id, (start, dur)) in video_clips.into_iter().zip(preview_slots.into_iter()) {
                    if let Some(c) = p.clip_mut(id) {
                        c.start = start;
                        c.duration = dur.max(min_dur);
                        if let Some(fx) = &shake {
                            c.effects.push(fx.clone());
                        }
                    }
                }
                for t in &mut p.tracks {
                    if t.kind == TrackKind::Video {
                        t.clips.sort_by_key(|c| (c.start, c.id));
                    }
                }
            });
            self.notify(trf!("Synced {} clip(s) to beat markers.", n));
            return;
        }
        if open {
            self.youtuber.montage = Some(d);
        }
    }

    fn montage_target_clips(&self) -> Vec<ClipId> {
        let p = self.project();
        let mut selected: Vec<(Tick, ClipId)> = self
            .selection
            .iter()
            .copied()
            .filter_map(|id| {
                let t = p.clip_track(id)?;
                (t.kind == TrackKind::Video)
                    .then_some(())
                    .and_then(|()| p.clip(id).map(|c| (c.start, id)))
            })
            .collect();
        if !selected.is_empty() {
            selected.sort_by_key(|(start, _)| *start);
            return selected.into_iter().map(|(_, id)| id).collect();
        }
        let Some(track) = p.tracks.iter().find(|t| t.kind == TrackKind::Video) else {
            return Vec::new();
        };
        let mut clips: Vec<(Tick, ClipId)> = track.clips.iter().map(|c| (c.start, c.id)).collect();
        clips.sort_by_key(|(start, _)| *start);
        clips.into_iter().map(|(_, id)| id).collect()
    }

    fn youtube_loudness_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.youtuber.loudness.take() else {
            return;
        };
        let progress = self.engine.loudness_progress();
        let mut open = true;
        let mut close = false;
        let mut apply_delta: Option<f32> = None;

        crate::floating::Window::new(tr("YouTube Loudness Normalizer (-14 LUFS)"))
            .id(egui::Id::new("youtube-loudness-dialog"))
            .open(&mut open)
            .default_size([410.0, 270.0])
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                let Some(p) = progress.as_ref() else {
                    ui.label(tr("No loudness scan running."));
                    return;
                };
                if !p.finished {
                    ui.label(tr("Measuring project EBU R 128 loudness…"));
                    ui.add(
                        egui::ProgressBar::new(p.done as f32 / p.total.max(1) as f32)
                            .desired_width(360.0)
                            .show_percentage(),
                    );
                    ctx.request_repaint();
                    return;
                }
                let Some(r) = p.report else {
                    ui.label(tr("Could not measure audio loudness (timeline may be silent)."));
                    return;
                };
                ui.horizontal(|ui| {
                    ui.label(tr("Target Platform:"));
                    ui.selectable_value(&mut d.target_lufs, -14.0, "YouTube (-14 LUFS)");
                    ui.selectable_value(&mut d.target_lufs, -13.0, "Shorts (-13 LUFS)");
                    ui.selectable_value(&mut d.target_lufs, -16.0, "Podcast (-16 LUFS)");
                });
                ui.separator();
                let valid = r.integrated.is_finite() && r.integrated > -70.0;
                let delta = if valid {
                    (d.target_lufs - r.integrated).clamp(-24.0, 24.0)
                } else {
                    0.0
                };
                egui::Grid::new("yt-lufs-grid")
                    .num_columns(2)
                    .spacing([14.0, 4.0])
                    .show(ui, |ui| {
                        ui.label(tr("Measured Integrated:"));
                        ui.label(
                            RichText::new(if valid {
                                format!("{:.1} LUFS", r.integrated)
                            } else {
                                "Silent".into()
                            })
                            .monospace()
                            .strong(),
                        );
                        ui.end_row();
                        ui.label(tr("Sample Peak:"));
                        ui.label(
                            RichText::new(format!("{:.1} dBFS", r.sample_peak))
                                .monospace(),
                        );
                        ui.end_row();
                        ui.label(tr("Recommended Master Gain:"));
                        ui.label(
                            RichText::new(format!("{:+.1} dB", delta))
                                .monospace()
                                .strong()
                                .color(theme::banana()),
                        );
                        ui.end_row();
                    });
                ui.add_space(4.0);
                ui.checkbox(
                    &mut d.add_limiter,
                    tr("Ensure -1.0 dB True-Peak Limiter on Master Bus"),
                );
                if valid && r.integrated > -14.0 {
                    ui.label(
                        RichText::new(format!(
                            "YouTube would turn this video down by {:.1} dB automatically.",
                            r.integrated - (-14.0)
                        ))
                        .size(11.5)
                        .color(Color32::from_rgb(255, 195, 95)),
                    );
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            valid && !d.applied,
                            egui::Button::new(RichText::new(tr("Apply to Master Bus")).strong()),
                        )
                        .clicked()
                    {
                        apply_delta = Some(delta as f32);
                        d.applied = true;
                    }
                    if ui.button(tr("Close")).clicked() {
                        close = true;
                    }
                });
                if d.applied {
                    ui.label(
                        RichText::new(tr("Master Bus calibrated!"))
                            .color(Color32::from_rgb(120, 225, 150)),
                    );
                }
            });

        if close {
            open = false;
        }

        if let Some(delta_db) = apply_delta {
            let add_limiter = d.add_limiter;
            let target = d.target_lufs;
            self.modify(|p| {
                p.master.gain_db = (p.master.gain_db + delta_db).clamp(-60.0, 24.0);
                if add_limiter
                    && !p
                        .master_fx
                        .iter()
                        .any(|e| matches!(e.kind, EffectKind::Limiter | EffectKind::StudioLimiter))
                {
                    let mut lim = Effect::new(EffectKind::Limiter);
                    lim.params = vec![-1.0, 50.0];
                    p.master_fx.push(lim);
                    p.master_fx_post_fader = true;
                }
            });
            self.notify(trf!(
                "Normalized Master Bus ({:+.1} dB) for {:.0} LUFS.",
                delta_db,
                target
            ));
        }

        if open {
            self.youtuber.loudness = Some(d);
        } else {
            self.engine.cancel_loudness_scan();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_youtube_timestamps_minutes_and_hours() {
        assert_eq!(format_timestamp(Tick::ZERO), "0:00");
        assert_eq!(format_timestamp(Tick::from_seconds(65)), "1:05");
        assert_eq!(format_timestamp(Tick::from_seconds(3661)), "1:01:01");
    }

    #[test]
    fn chapters_auto_adds_zero_intro_and_checks_rules() {
        let mut p = Project::default();
        let m1 = p.add_marker(Tick::from_seconds(25));
        p.rename_marker(m1, "First Fight".into());
        let m2 = p.add_marker(Tick::from_seconds(75));
        p.rename_marker(m2, "Climax".into());

        let rep = build_youtube_chapters(&p, true, true, "Intro");
        assert_eq!(rep.count, 3);
        assert!(rep.warnings.is_empty(), "{:?}", rep.warnings);
        assert_eq!(rep.text, "0:00 Intro\n0:25 First Fight\n1:15 Climax");
    }

    #[test]
    fn chapters_warns_when_fewer_than_three_or_too_close() {
        let mut p = Project::default();
        let m1 = p.add_marker(Tick::from_seconds(0));
        p.rename_marker(m1, "Start".into());
        let m2 = p.add_marker(Tick::from_seconds(5));
        p.rename_marker(m2, "Too Soon".into());

        let rep = build_youtube_chapters(&p, false, false, "Intro");
        assert_eq!(rep.count, 2);
        assert!(rep.warnings.len() >= 2);
    }

    #[test]
    fn beat_sync_slots_respect_beats_per_cut_and_crossfade() {
        let beats: Vec<Tick> = (0..=8).map(|i| Tick::from_seconds(i)).collect();
        let xfade = Tick::from_seconds_f64(0.1);
        let slots = compute_beat_sync_slots(&beats, 3, 2, xfade, Tick::from_seconds_f64(0.05));
        assert_eq!(slots.len(), 3);
        assert_eq!(slots[0], (Tick::from_seconds(0), Tick::from_seconds(2) + xfade));
        assert_eq!(slots[1], (Tick::from_seconds(2), Tick::from_seconds(2) + xfade));
        assert_eq!(slots[2], (Tick::from_seconds(4), Tick::from_seconds(2)));
    }
}
