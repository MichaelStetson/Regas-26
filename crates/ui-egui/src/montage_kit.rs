//! Shared Lyric & Neon Montage Engine for both Human UI and AI MCP tools.
//!
//! Turns tedious multi-track kinetic-lyric / PiP chorus-drop / beat-hit
//! workflows into clean 1-step, fully undoable timeline operations:
//! - Kinetic / Karaoke / Chorus Pop / Stretched Glow lyric tracks
//! - PiP Chorus Drop over animated cosmic particle backdrops (NightSky + Bokeh)
//! - Keyframed Beat Impact Hits (Zoom Blur, Kaleidoscope, Neon Flash, Shake, Velocity Ramp)
//! - Balanced Neon / Cyber / Clean High-FPS montage looks (with Frame Blend)

use std::collections::BTreeMap;

use bv_core::Tick;
use bv_timeline::{
    ClipId, Effect, EnvelopeKind, EnvelopePoint, Generator, KeyCurve, MediaInfo, PluginFx,
    PluginKey, PluginParam, PluginValue, Project, ResampleMode, TrackId, TrackKind,
};

/// Color palette for lyric glow, cosmic backdrops, and montage looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MontageTheme {
    #[default]
    NeonMagenta,
    CyberCyan,
    Ultraviolet,
    GoldEmber,
}

impl MontageTheme {
    pub(crate) const ALL: [MontageTheme; 4] = [
        MontageTheme::NeonMagenta,
        MontageTheme::CyberCyan,
        MontageTheme::Ultraviolet,
        MontageTheme::GoldEmber,
    ];

    pub(crate) fn parse(s: &str) -> Option<MontageTheme> {
        match s.trim().to_ascii_lowercase().as_str() {
            "magenta" | "neon_magenta" | "pink" => Some(MontageTheme::NeonMagenta),
            "cyan" | "cyber_cyan" | "teal" | "blue" => Some(MontageTheme::CyberCyan),
            "ultraviolet" | "purple" | "violet" => Some(MontageTheme::Ultraviolet),
            "gold" | "gold_ember" | "amber" | "orange" => Some(MontageTheme::GoldEmber),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            MontageTheme::NeonMagenta => "Neon Magenta",
            MontageTheme::CyberCyan => "Cyber Cyan",
            MontageTheme::Ultraviolet => "Ultraviolet",
            MontageTheme::GoldEmber => "Gold Ember",
        }
    }

    /// (primary_text, accent_text, glow_near, glow_far, sky_dark, milky_way, bokeh1, bokeh2)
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

/// Kinetic lyric visual style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum LyricStyle {
    /// Word-by-word highlight inside the full line (active word bolded/enlarged
    /// and shifted toward the theme accent color).
    #[default]
    Karaoke,
    /// Punchy tilted chorus pops ("Who's that" -> "Chick?") with scale-in snap.
    ChorusPop,
    /// Large glowing centered/lower vocal lyric with zoom-blur bloom entry.
    StretchedGlow,
}

impl LyricStyle {
    pub(crate) const ALL: [LyricStyle; 3] = [
        LyricStyle::Karaoke,
        LyricStyle::ChorusPop,
        LyricStyle::StretchedGlow,
    ];

    pub(crate) fn parse(s: &str) -> Option<LyricStyle> {
        match s.trim().to_ascii_lowercase().as_str() {
            "karaoke" | "word_highlight" => Some(LyricStyle::Karaoke),
            "chorus_pop" | "pop" | "tilted" => Some(LyricStyle::ChorusPop),
            "stretched_glow" | "glow" | "vocal" => Some(LyricStyle::StretchedGlow),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            LyricStyle::Karaoke => "Karaoke (Word Highlight)",
            LyricStyle::ChorusPop => "Chorus Pop (Tilted Snap)",
            LyricStyle::StretchedGlow => "Stretched Vocal Glow",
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

/// Parameters for generating a complete glowing kinetic lyric track.
#[derive(Clone, Debug)]
pub(crate) struct LyricSequenceSpec {
    pub(crate) lines: Vec<LyricLine>,
    pub(crate) style: LyricStyle,
    pub(crate) theme: MontageTheme,
    pub(crate) font: String,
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
}

impl ImpactStyle {
    pub(crate) const ALL: [ImpactStyle; 5] = [
        ImpactStyle::ZoomBlur,
        ImpactStyle::Kaleidoscope,
        ImpactStyle::NeonFlash,
        ImpactStyle::CameraShake,
        ImpactStyle::VelocityRamp,
    ];

    pub(crate) fn parse(s: &str) -> Option<ImpactStyle> {
        match s.trim().to_ascii_lowercase().as_str() {
            "zoom_blur" | "zoom" => Some(ImpactStyle::ZoomBlur),
            "kaleidoscope" | "mirror" => Some(ImpactStyle::Kaleidoscope),
            "neon_flash" | "glow_flash" | "flash" => Some(ImpactStyle::NeonFlash),
            "camera_shake" | "shake" => Some(ImpactStyle::CameraShake),
            "velocity_ramp" | "velocity" | "speed_ramp" => Some(ImpactStyle::VelocityRamp),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            ImpactStyle::ZoomBlur => "Zoom Blur Hit",
            ImpactStyle::Kaleidoscope => "Kaleidoscope Mirror Flash",
            ImpactStyle::NeonFlash => "Neon Glow + RGB Split Flash",
            ImpactStyle::CameraShake => "Camera Shake Impact",
            ImpactStyle::VelocityRamp => "Velocity Beat Ramp",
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
}

/// Overall montage look presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MontageLook {
    NeonMagenta,
    CyberCyan,
    Ultraviolet,
    CleanHighFps,
}

impl MontageLook {
    pub(crate) const ALL: [MontageLook; 4] = [
        MontageLook::NeonMagenta,
        MontageLook::CyberCyan,
        MontageLook::Ultraviolet,
        MontageLook::CleanHighFps,
    ];

    pub(crate) fn parse(s: &str) -> Option<MontageLook> {
        match s.trim().to_ascii_lowercase().as_str() {
            "neon_magenta" | "magenta" => Some(MontageLook::NeonMagenta),
            "cyber_cyan" | "cyan" => Some(MontageLook::CyberCyan),
            "ultraviolet" | "purple" => Some(MontageLook::Ultraviolet),
            "clean_high_fps" | "clean" => Some(MontageLook::CleanHighFps),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            MontageLook::NeonMagenta => "Neon Magenta Glow + Frame Blend",
            MontageLook::CyberCyan => "Cyber Cyan Glow + Frame Blend",
            MontageLook::Ultraviolet => "Ultraviolet Glow + Frame Blend",
            MontageLook::CleanHighFps => "Clean High-FPS Crisp + Frame Blend",
        }
    }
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

    // Plain lines: snap to markers starting at/after `fallback_start` if enough exist.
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

fn titles_plugin(
    text: &str,
    font: &str,
    size: f64,
    loc_y: f64,
    color: [f64; 3],
    styles: Option<String>,
    tracking: f64,
) -> PluginFx {
    let mut params = BTreeMap::new();
    params.insert("text".into(), text_param(text));
    params.insert("font".into(), text_param(font));
    params.insert("size".into(), num_param(vec![size]));
    params.insert("bold".into(), num_param(vec![1.0]));
    params.insert("justification".into(), num_param(vec![1.0])); // Center
    params.insert("anchor".into(), num_param(vec![4.0])); // Center
    params.insert("location".into(), num_param(vec![0.5, loc_y]));
    params.insert(
        "textColor".into(),
        num_param(vec![color[0], color[1], color[2], 1.0]),
    );
    params.insert("background".into(), num_param(vec![0.0, 0.0, 0.0, 0.0]));
    params.insert("tracking".into(), num_param(vec![tracking]));
    params.insert("outlineWidth".into(), num_param(vec![4.0]));
    params.insert("outlineColor".into(), num_param(vec![0.0, 0.0, 0.0, 0.92]));
    params.insert("shadowEnable".into(), num_param(vec![1.0]));
    params.insert("shadowColor".into(), num_param(vec![0.0, 0.0, 0.0, 0.85]));
    params.insert("shadowOffsetX".into(), num_param(vec![0.05]));
    params.insert("shadowOffsetY".into(), num_param(vec![0.07]));
    params.insert("shadowBlur".into(), num_param(vec![0.18]));
    if let Some(st) = styles {
        params.insert("styles".into(), text_param(st));
    }
    PluginFx {
        id: bv_engine::plugins::TITLES_ID.to_string(),
        version: [1, 0],
        name: "Titles & Text".to_string(),
        params,
    }
}

fn lerp_rgb(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// Inserts a glowing kinetic lyric track at the top of the timeline and returns
/// `(track_id, created_clip_ids)`.
pub(crate) fn add_lyric_sequence(
    p: &mut Project,
    spec: &LyricSequenceSpec,
) -> (TrackId, Vec<ClipId>) {
    let track_id = p.insert_track_at(TrackKind::Video, 0);
    if let Some(t) = p.track_by_id_mut(track_id) {
        t.name = format!("Lyrics ({})", spec.style.label());
        if spec.glow_amount > 0.5 {
            t.effects.push(super_glow_fx(spec.theme, spec.glow_amount));
        }
        if spec.aberration.abs() > 0.05 {
            t.effects.push(aberration_fx(spec.aberration));
        }
    }

    let c = spec.theme.colors();
    let min_dur = p.min_clip_duration();
    let mut created = Vec::new();

    for (line_idx, line) in spec.lines.iter().enumerate() {
        let total = (line.end - line.start).max(min_dur);
        match spec.style {
            LyricStyle::Karaoke => {
                // Split into word spans (character offsets in UTF-8 char indices for `styles`).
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
                    let frac = if n > 1 {
                        wi as f64 / (n - 1) as f64
                    } else {
                        1.0
                    };
                    let color = lerp_rgb(c.primary, c.accent, frac);
                    let pop_size = (spec.size * 1.24).round();
                    let style_run = format!("{ch_start} {ch_end} size={pop_size};bold=1;");
                    let fx = titles_plugin(
                        &line.text,
                        &spec.font,
                        spec.size,
                        spec.location_y,
                        color,
                        Some(style_run),
                        0.0,
                    );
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
                let fx = titles_plugin(
                    &line.text,
                    &spec.font,
                    spec.size * 1.28,
                    spec.location_y,
                    color,
                    None,
                    0.04,
                );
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
                let fx = titles_plugin(
                    &line.text,
                    &spec.font,
                    spec.size * 1.35,
                    spec.location_y,
                    color,
                    None,
                    0.18,
                );
                let info = MediaInfo::generated(Generator::Plugin(Box::new(fx)), &p.settings);
                let m = p.add_media(info);
                if let Ok(ids) = p.insert_media(m, line.start, Some(track_id), None)
                    && let Some(&cid) = ids.first()
                {
                    let _ = p.set_clip_duration(cid, total);
                    if let Some(clip) = p.clip_mut(cid) {
                        clip.effects.push(zoom_blur_hit_fx(1.0));
                    }
                    created.push(cid);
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

fn zoom_blur_hit_fx(intensity: f32) -> Effect {
    let peak = (28.0 * f64::from(intensity.clamp(0.2, 2.5))).min(60.0);
    let decay = Tick::from_seconds_f64(0.24);
    let mut params = BTreeMap::new();
    params.insert("center".into(), num_param(vec![0.5, 0.5]));
    params.insert("clear".into(), num_param(vec![6.0]));
    params.insert(
        "zoom".into(),
        PluginParam {
            value: PluginValue::Num(vec![0.0]),
            keys: vec![
                key_num(Tick::ZERO, vec![peak], KeyCurve::Smooth),
                key_num(decay, vec![0.0], KeyCurve::Smooth),
            ],
        },
    );
    Effect::plugin(PluginFx {
        id: format!("{}ZoomSpinBlur", bv_engine::plugins::PACK_PREFIX),
        version: [1, 0],
        name: "Zoom & Spin Blur (Beat Hit)".to_string(),
        params,
    })
}

fn kaleidoscope_hit_fx(intensity: f32) -> Vec<Effect> {
    let decay = Tick::from_seconds_f64(0.28);
    let mut kparams = BTreeMap::new();
    kparams.insert("center".into(), num_param(vec![0.5, 0.5]));
    kparams.insert("sides".into(), num_param(vec![4.0]));
    kparams.insert("kind".into(), num_param(vec![0.0]));
    kparams.insert(
        "zoom".into(),
        PluginParam {
            value: PluginValue::Num(vec![100.0]),
            keys: vec![
                key_num(
                    Tick::ZERO,
                    vec![100.0 + 45.0 * f64::from(intensity.clamp(0.2, 2.0))],
                    KeyCurve::Smooth,
                ),
                key_num(decay, vec![100.0], KeyCurve::Smooth),
            ],
        },
    );
    kparams.insert(
        "spin".into(),
        PluginParam {
            value: PluginValue::Num(vec![0.0]),
            keys: vec![
                key_num(
                    Tick::ZERO,
                    vec![24.0 * f64::from(intensity.clamp(0.2, 2.0))],
                    KeyCurve::Smooth,
                ),
                key_num(decay, vec![0.0], KeyCurve::Smooth),
            ],
        },
    );
    let kaleid = Effect::plugin(PluginFx {
        id: format!("{}Kaleidoscope", bv_engine::plugins::PACK_PREFIX),
        version: [1, 0],
        name: "Kaleidoscope (Beat Flash)".to_string(),
        params: kparams,
    });
    vec![kaleid, zoom_blur_hit_fx(intensity * 1.1)]
}

fn neon_flash_hit_fx(intensity: f32) -> Vec<Effect> {
    let decay = Tick::from_seconds_f64(0.25);
    let k = f64::from(intensity.clamp(0.2, 2.5));
    let mut gparams = BTreeMap::new();
    gparams.insert(
        "near".into(),
        PluginParam {
            value: PluginValue::Num(vec![0.0]),
            keys: vec![
                key_num(Tick::ZERO, vec![(160.0 * k).min(300.0)], KeyCurve::Smooth),
                key_num(decay, vec![0.0], KeyCurve::Smooth),
            ],
        },
    );
    gparams.insert(
        "middle".into(),
        PluginParam {
            value: PluginValue::Num(vec![0.0]),
            keys: vec![
                key_num(Tick::ZERO, vec![(115.0 * k).min(300.0)], KeyCurve::Smooth),
                key_num(decay, vec![0.0], KeyCurve::Smooth),
            ],
        },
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
        PluginParam {
            value: PluginValue::Num(vec![0.0]),
            keys: vec![
                key_num(Tick::ZERO, vec![(8.0 * k).min(20.0)], KeyCurve::Smooth),
                key_num(decay, vec![0.0], KeyCurve::Smooth),
            ],
        },
    );
    let rgb = Effect::plugin(PluginFx {
        id: format!("{}Aberration", bv_engine::plugins::PACK_PREFIX),
        version: [1, 0],
        name: "Chromatic Aberration (Beat Flash)".to_string(),
        params: aparams,
    });
    vec![glow, rgb]
}

fn camera_shake_hit_fx(intensity: f32) -> Effect {
    let s = (6.5 * f64::from(intensity.clamp(0.2, 2.5))).min(18.0);
    let decay = Tick::from_seconds_f64(0.22);
    let key_param = |peak: f64| PluginParam {
        value: PluginValue::Num(vec![0.0]),
        keys: vec![
            key_num(Tick::ZERO, vec![peak], KeyCurve::Smooth),
            key_num(decay, vec![0.0], KeyCurve::Smooth),
        ],
    };
    let mut params = BTreeMap::new();
    params.insert("style".into(), num_param(vec![1.0]));
    params.insert("rate".into(), num_param(vec![5.5]));
    params.insert("moveX".into(), key_param(s));
    params.insert("moveY".into(), key_param(s * 0.85));
    params.insert("turn".into(), key_param(s * 0.45));
    params.insert("zoom".into(), key_param(s * 0.9));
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

/// Applies a keyframed beat-impact preset to `clip_id`. Returns `true` if applied.
pub(crate) fn add_beat_impact(
    p: &mut Project,
    clip_id: ClipId,
    style: ImpactStyle,
    intensity: f32,
) -> bool {
    let Some(dur) = p.clip(clip_id).map(|c| c.duration) else {
        return false;
    };
    match style {
        ImpactStyle::ZoomBlur => {
            if let Some(c) = p.clip_mut(clip_id) {
                c.effects.push(zoom_blur_hit_fx(intensity));
                return true;
            }
        }
        ImpactStyle::Kaleidoscope => {
            if let Some(c) = p.clip_mut(clip_id) {
                c.effects.extend(kaleidoscope_hit_fx(intensity));
                return true;
            }
        }
        ImpactStyle::NeonFlash => {
            if let Some(c) = p.clip_mut(clip_id) {
                c.effects.extend(neon_flash_hit_fx(intensity));
                return true;
            }
        }
        ImpactStyle::CameraShake => {
            if let Some(c) = p.clip_mut(clip_id) {
                c.effects.push(camera_shake_hit_fx(intensity));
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
            let peak = (1.6 + 0.8 * intensity.clamp(0.2, 2.0)).min(3.0);
            let dip = (0.72 - 0.14 * intensity.clamp(0.2, 2.0)).max(0.35);
            let t_peak = Tick::from_seconds_f64(0.14).min(Tick(dur.0 / 3));
            let t_dip = Tick::from_seconds_f64(0.45).min(Tick(dur.0 * 2 / 3));
            let t_end = dur.max(t_dip + Tick::from_seconds_f64(0.1));
            if let Some(c) = p.clip_mut(clip_id)
                && let Some(env) = c
                    .envelopes
                    .iter_mut()
                    .find(|e| e.kind == EnvelopeKind::Velocity)
            {
                env.points = vec![
                    EnvelopePoint {
                        at: Tick::ZERO,
                        value: peak,
                        curve: KeyCurve::Smooth,
                    },
                    EnvelopePoint {
                        at: t_peak,
                        value: dip,
                        curve: KeyCurve::Smooth,
                    },
                    EnvelopePoint {
                        at: t_dip,
                        value: 1.0,
                        curve: KeyCurve::Smooth,
                    },
                    EnvelopePoint {
                        at: t_end,
                        value: 1.0,
                        curve: KeyCurve::Linear,
                    },
                ];
                return true;
            }
        }
    }
    false
}

/// Shrinks gameplay during `[spec.start, spec.end]` into a smooth framed PiP box
/// over an animated cosmic starry/bokeh backdrop track placed below it.
/// Returns `(backdrop_track_id, affected_clip_ids)`.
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

        let mut pip_params = BTreeMap::new();
        pip_params.insert("location".into(), num_param(vec![0.5, 0.5]));
        pip_params.insert("angle".into(), num_param(vec![0.0]));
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
            c.effects.push(pip_fx);
            c.effects.push(vig_fx);
        }
        if is_first
            && let Some(impact) = spec.entry_impact
        {
            add_beat_impact(p, cid, impact, 1.0);
        }
    }

    // Insert an animated cosmic backdrop track directly BELOW the gameplay video track.
    let insert_at = p
        .track_index(video_track)
        .map(|i| i + 1)
        .unwrap_or(p.tracks.len());
    let backdrop_track = p.insert_track_at(TrackKind::Video, insert_at);
    let c = spec.theme.colors();
    if let Some(t) = p.track_by_id_mut(backdrop_track) {
        t.name = format!("Cosmic Backdrop ({})", spec.theme.label());
        // Add drifting animated bokeh lights on top of the night sky!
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
    let sky_fx = PluginFx {
        id: format!("{}NightSky", bv_engine::plugins::PACK_PREFIX),
        version: [1, 0],
        name: "Night Sky".to_string(),
        params: sky_params,
    };
    let info = MediaInfo::generated(Generator::Plugin(Box::new(sky_fx)), &p.settings);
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
pub(crate) fn apply_montage_look(p: &mut Project, track: Option<TrackId>, look: MontageLook) {
    p.settings.resample = ResampleMode::FrameBlend;

    let effects = match look {
        MontageLook::NeonMagenta => {
            let mut hs = BTreeMap::new();
            hs.insert("saturation".into(), num_param(vec![114.0]));
            hs.insert("vibrance".into(), num_param(vec![18.0]));
            hs.insert("tint".into(), num_param(vec![1.0, 0.35, 0.92]));
            hs.insert("tintAmount".into(), num_param(vec![10.0]));
            vec![
                Effect::plugin(PluginFx {
                    id: format!("{}HueSaturation", bv_engine::plugins::PACK_PREFIX),
                    version: [1, 0],
                    name: "Hue & Saturation".to_string(),
                    params: hs,
                }),
                super_glow_fx(MontageTheme::NeonMagenta, 42.0),
                aberration_fx(1.2),
            ]
        }
        MontageLook::CyberCyan => {
            let mut hs = BTreeMap::new();
            hs.insert("saturation".into(), num_param(vec![112.0]));
            hs.insert("vibrance".into(), num_param(vec![16.0]));
            hs.insert("tint".into(), num_param(vec![0.2, 0.92, 1.0]));
            hs.insert("tintAmount".into(), num_param(vec![10.0]));
            vec![
                Effect::plugin(PluginFx {
                    id: format!("{}HueSaturation", bv_engine::plugins::PACK_PREFIX),
                    version: [1, 0],
                    name: "Hue & Saturation".to_string(),
                    params: hs,
                }),
                super_glow_fx(MontageTheme::CyberCyan, 38.0),
                aberration_fx(1.1),
            ]
        }
        MontageLook::Ultraviolet => {
            let mut hs = BTreeMap::new();
            hs.insert("saturation".into(), num_param(vec![114.0]));
            hs.insert("vibrance".into(), num_param(vec![18.0]));
            hs.insert("tint".into(), num_param(vec![0.68, 0.36, 1.0]));
            hs.insert("tintAmount".into(), num_param(vec![12.0]));
            vec![
                Effect::plugin(PluginFx {
                    id: format!("{}HueSaturation", bv_engine::plugins::PACK_PREFIX),
                    version: [1, 0],
                    name: "Hue & Saturation".to_string(),
                    params: hs,
                }),
                super_glow_fx(MontageTheme::Ultraviolet, 40.0),
                aberration_fx(1.2),
            ]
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

    if let Some(tid) = track {
        if let Some(t) = p.track_by_id_mut(tid) {
            t.effects.extend(effects);
        }
    } else {
        p.video_output_fx.extend(effects);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn karaoke_sequence_creates_glowing_track_and_word_clips() {
        let mut p = Project::default();
        let spec = LyricSequenceSpec {
            lines: vec![LyricLine {
                start: Tick::from_seconds(10),
                end: Tick::from_seconds(12),
                text: "Too hot for you".into(),
            }],
            style: LyricStyle::Karaoke,
            theme: MontageTheme::NeonMagenta,
            font: "Impact".into(),
            size: 36.0,
            location_y: 0.22,
            glow_amount: 80.0,
            aberration: 1.5,
        };
        let (tid, clips) = add_lyric_sequence(&mut p, &spec);
        assert_eq!(clips.len(), 4);
        let track = p.track(tid).unwrap();
        assert_eq!(track.effects.len(), 2); // SuperGlow + Aberration
    }

    #[test]
    fn pip_chorus_drop_adds_cosmic_backdrop_and_pip_fx() {
        let mut p = Project::default();
        let vid_track = p.insert_track_at(TrackKind::Video, 0);
        let m = p.add_media(MediaInfo::generated(
            Generator::Plugin(Box::new(titles_plugin(
                "clip",
                "Arial",
                24.0,
                0.5,
                [1.0, 1.0, 1.0],
                None,
                0.0,
            ))),
            &p.settings,
        ));
        let ids = p.insert_media(m, Tick::ZERO, Some(vid_track), None).unwrap();
        let _ = p.set_clip_duration(ids[0], Tick::from_seconds(20));

        let (bg_track, affected) = add_pip_chorus_drop(
            &mut p,
            &PipDropSpec {
                start: Tick::from_seconds(5),
                end: Tick::from_seconds(12),
                video_track: Some(vid_track),
                theme: MontageTheme::CyberCyan,
                scale: 0.72,
                entry_impact: Some(ImpactStyle::ZoomBlur),
            },
        )
        .unwrap();
        assert_eq!(affected.len(), 1);
        assert!(p.track_index(bg_track).unwrap() > p.track_index(vid_track).unwrap());
        let clip = p.clip(affected[0]).unwrap();
        assert!(clip.effects.len() >= 3); // PiP + Vignette + ZoomBlur
    }
}
