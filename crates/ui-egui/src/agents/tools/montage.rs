//! High-level montage, beat-detection, lyric, PiP drop, storytelling card,
//! 3D Polaroid showcase, and punch-in zoom tools for AI agents.
//!
//! Shares the exact same `montage_kit` engine used by Regas's GUI dialogs so
//! AI agents can build documentary storytelling edits and After Effects-style
//! hyper-edit montages in a few deterministic, 1-step undoable calls.

use bv_core::Tick;
use bv_timeline::MediaId;
use serde_json::{Value, json};

use super::{Args, Kind, Tool, arg, choice, clip_of, media_of, track_at};
use crate::agents::{Outcome, Output};
use crate::app::BananaApp;
use crate::montage_kit::{
    self, ImpactStyle, LyricLine, LyricSequenceSpec, LyricStyle, MontageLook, MontageTheme,
    PipBackdrop, PipDropSpec, PolaroidLayout, PolaroidShowcaseRequest, PunchZoomRequest,
    StoryAnim, StoryCardRequest, StoryStageStyle,
};

fn done(v: Value) -> Outcome {
    Ok(Output::value(v))
}

pub(super) fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "detect_beats",
            title: "Detect Beats & Tempo",
            description: "Analyze an imported audio or video media item's sound to detect its BPM and exact beat timestamps (in seconds). Optionally adds timeline markers on every detected beat and updates the project's tempo.",
            properties: || {
                json!({
                    "media": arg("integer", "Media id from list_media / import_media."),
                    "stream": arg("integer", "Audio stream index (default 0)."),
                    "sensitivity": arg("number", "Beat sensitivity 0.0–1.0 (default 0.5; higher keeps more beats)."),
                    "add_markers": arg("boolean", "If true, places timeline markers at each detected beat (default false)."),
                    "offset": arg("number", "Timeline offset in seconds to add to beat markers (default 0.0)."),
                    "set_tempo": arg("boolean", "If true and BPM is detected, sets project tempo to the detected BPM (default false)."),
                })
            },
            required: &["media"],
            kind: Kind::Edit,
            run: detect_beats,
        },
        Tool {
            name: "add_lyric_sequence",
            title: "Add Kinetic / Karaoke Lyrics",
            description: "Create a dedicated glowing Lyrics video track at the top of the timeline with Super Glow + Chromatic Aberration and timed kinetic/karaoke/chorus/wave/arc/wide-ghost text events. Pass either `lines` ([{start, end, text}]) or `lrc` (LRC-timestamped or plain lines).",
            properties: || {
                json!({
                    "lines": {
                        "type": "array",
                        "description": "Timed lyric objects: [{\"start\": 30.2, \"end\": 32.0, \"text\": \"I just wanna Dance\"}].",
                        "items": {
                            "type": "object",
                            "properties": {
                                "start": {"type": "number"},
                                "end": {"type": "number"},
                                "text": {"type": "string"}
                            },
                            "required": ["start", "end", "text"]
                        }
                    },
                    "lrc": arg("string", "Optional LRC text (`[0:30.20] I just wanna Dance`) or newline-separated lines (auto-placed on beat markers)."),
                    "style": choice(
                        &["karaoke", "chorus_pop", "stretched_glow", "wave_bounce", "arc_scatter", "wide_ghost"],
                        "Lyric animation style (default: karaoke)."
                    ),
                    "theme": choice(
                        &["neon_magenta", "cyber_cyan", "ultraviolet", "gold_ember", "ember_orange", "toxic_lime"],
                        "Neon glow and highlight palette (default: neon_magenta)."
                    ),
                    "font": arg("string", "Font family name (e.g. \"Minecraft\", \"Impact\", \"Segoe UI\")."),
                    "bold": arg("boolean", "Use bold weight (defaults to false for pixel/Minecraft fonts, true otherwise)."),
                    "size": arg("number", "Base font size in Regas title points (default 36)."),
                    "y": arg("number", "Vertical position 0.0 (bottom) to 1.0 (top) (default 0.24)."),
                    "glow": arg("number", "Super Glow strength 0–200 (default 78)."),
                    "aberration": arg("number", "Chromatic aberration RGB fringe 0–10 (default 1.4)."),
                })
            },
            required: &[],
            kind: Kind::Edit,
            run: add_lyric_sequence,
        },
        Tool {
            name: "add_pip_chorus_drop",
            title: "Add PiP Chorus Drop",
            description: "Shrink gameplay smoothly into a framed floating Picture-in-Picture card during [start, end] over an animated Cosmic Stars, Acid Bokeh, or Warp Streaks backdrop track placed below it, with optional animated tilt, curved Fisheye warp, drop shadow, and entry beat impact.",
            properties: || {
                json!({
                    "start": arg("number", "Chorus drop start time in seconds."),
                    "end": arg("number", "Chorus drop end time in seconds."),
                    "track": arg("integer", "Gameplay video track index (default: top non-lyric video track)."),
                    "theme": choice(
                        &["neon_magenta", "cyber_cyan", "ultraviolet", "gold_ember", "ember_orange", "toxic_lime"],
                        "Backdrop palette (default: neon_magenta)."
                    ),
                    "backdrop": choice(
                        &["cosmic_stars", "acid_bokeh", "warp_streaks"],
                        "Animated backdrop generator (default: cosmic_stars)."
                    ),
                    "scale": arg("number", "Framed PiP scale 0.35–0.92 (default 0.72)."),
                    "tilt_deg": arg("number", "Optional animated tilt swing in degrees, -30 to +30 (default 0.0)."),
                    "curve_warp": arg("boolean", "Add subtle curved-screen Fisheye bulge to the PiP card (default false)."),
                    "drop_shadow": arg("boolean", "Add soft Drop Shadow behind the floating PiP card (default true)."),
                    "entry_impact": choice(
                        &["none", "zoom_blur", "kaleidoscope", "neon_flash", "camera_shake", "velocity_ramp", "tile_whip", "ember_letterbox"],
                        "Optional hit effect on drop entry (default: zoom_blur)."
                    ),
                })
            },
            required: &["start", "end"],
            kind: Kind::Edit,
            run: add_pip_chorus_drop,
        },
        Tool {
            name: "add_beat_impact",
            title: "Add Beat Impact Hit",
            description: "Attach a keyframed beat-impact preset (Zoom Blur, Kaleidoscope, Neon Flash, Camera Shake, Velocity Ramp up to +1000%, Tile Whip, or Ember Letterbox) to one or more video events at clip start or an optional mid-clip timeline timestamp `at`.",
            properties: || {
                json!({
                    "event": arg("integer", "Single video event id."),
                    "events": {
                        "type": "array",
                        "description": "Multiple video event ids to hit at once.",
                        "items": {"type": "integer"}
                    },
                    "style": choice(
                        &["zoom_blur", "kaleidoscope", "neon_flash", "camera_shake", "velocity_ramp", "tile_whip", "ember_letterbox"],
                        "Impact preset (default: zoom_blur)."
                    ),
                    "intensity": arg("number", "Intensity multiplier 0.2–2.5 (default 1.0)."),
                    "at": arg("number", "Optional timeline timestamp in seconds to place the hit mid-clip (omit for clip start)."),
                })
            },
            required: &[],
            kind: Kind::Edit,
            run: add_beat_impact,
        },
        Tool {
            name: "apply_montage_look",
            title: "Apply Montage Look",
            description: "Apply a balanced montage color/glow look to a video track (or Video Output if omitted) and enable linear-light Frame Blending for smooth high-FPS exports. Replaces any existing look pass cleanly.",
            properties: || {
                json!({
                    "look": choice(
                        &["neon_magenta", "cyber_cyan", "ultraviolet", "ember_orange", "toxic_lime", "clean_high_fps"],
                        "Visual look preset."
                    ),
                    "track": arg("integer", "Optional video track index (omit to apply on Video Output)."),
                })
            },
            required: &["look"],
            kind: Kind::Edit,
            run: apply_montage_look,
        },
        Tool {
            name: "add_story_card",
            title: "Add Storytelling / Documentary Card",
            description: "Creates a documentary storytelling card with inline color & pill highlights (`{red:word}`, `{green:500}`, `{#FF44CC:word}`, `{pill:gold:HUGE}`) over a White Studio, Dark Void, or Transparent Gameplay Overlay stage, with optional framed gameplay inset and polygon iris wipe entrance.",
            properties: || {
                json!({
                    "text": arg("string", "Caption text supporting inline markup like \"he {red:loves} bedwars\" or \"{pill:gold:HUGE}\"."),
                    "stage": choice(
                        &["white_studio", "dark_void", "overlay"],
                        "Stage backdrop style (default: white_studio)."
                    ),
                    "start": arg("number", "Card start time in seconds."),
                    "end": arg("number", "Card end time in seconds."),
                    "animation": choice(
                        &["typewriter_fade", "recede_fade", "pop", "static"],
                        "Text entrance animation (default: typewriter_fade)."
                    ),
                    "font": arg("string", "Font family name (default \"Segoe UI\")."),
                    "size": arg("number", "Font size in Regas title points (default 40)."),
                    "y": arg("number", "Optional vertical text position 0.0 (bottom) to 1.0 (top)."),
                    "inset_media": arg("integer", "Optional media id to place as a framed gameplay inset below the caption."),
                    "inset_scale": arg("number", "Framed gameplay inset scale 0.2–0.9 (default 0.56)."),
                    "inset_y": arg("number", "Optional vertical center of framed inset 0.1–0.9 (default 0.38)."),
                    "iris_wipe_in": arg("boolean", "Attach an octagon PolygonWipe portal entrance transition (default false)."),
                })
            },
            required: &["text", "start", "end"],
            kind: Kind::Edit,
            run: add_story_card,
        },
        Tool {
            name: "add_polaroid_showcase",
            title: "Add 3D Polaroid Showcase",
            description: "Creates a floating 3D Polaroid hero card or 3-card 3D perspective shelf over a Dark Void backdrop with smooth perspective drift and optional `{red:word}` top/bottom captions.",
            properties: || {
                json!({
                    "media": {
                        "type": "array",
                        "description": "1 to 3 imported media IDs to frame as 3D Polaroid cards.",
                        "items": {"type": "integer"}
                    },
                    "start": arg("number", "Showcase start time in seconds."),
                    "end": arg("number", "Showcase end time in seconds."),
                    "layout": choice(
                        &["hero", "shelf_3d"],
                        "Polaroid layout: single hero card or 3-card 3D perspective shelf (default: shelf_3d when >1 media, else hero)."
                    ),
                    "top_caption": arg("string", "Optional top caption (supports `{red:word}` inline markup)."),
                    "bottom_caption": arg("string", "Optional bottom caption (supports `{gold:word}` inline markup)."),
                    "font": arg("string", "Caption font family (default \"Segoe UI\")."),
                })
            },
            required: &["media", "start", "end"],
            kind: Kind::Edit,
            run: add_polaroid_showcase,
        },
        Tool {
            name: "add_punch_zoom",
            title: "Add Punch-In Zoom Callout",
            description: "Keyframes a smooth ease-in -> hold -> ease-out Pan/Crop zoom onto a target point `(x, y)` on a video event in 1 atomic undo step.",
            properties: || {
                json!({
                    "event": arg("integer", "Video event id."),
                    "start": arg("number", "Zoom-in start time on the timeline (seconds)."),
                    "end": arg("number", "Zoom-out end time on the timeline (seconds)."),
                    "zoom": arg("number", "Target zoom factor 1.05–8.0 (default 1.85)."),
                    "x": arg("number", "Target horizontal center -1.0 (left) to +1.0 (right) (default 0.0)."),
                    "y": arg("number", "Target vertical center -1.0 (top) to +1.0 (bottom) (default 0.0)."),
                    "ease": arg("number", "Ease-in / ease-out duration in seconds, 0.05–2.0 (default 0.28)."),
                })
            },
            required: &["event", "start", "end"],
            kind: Kind::Edit,
            run: add_punch_zoom,
        },
    ]
}

fn detect_beats(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let media_id = a.u64("media")?;
    let stream = a.opt_u64("stream")?.unwrap_or(0) as u16;
    let sensitivity = a.opt_f64("sensitivity")?.unwrap_or(0.5).clamp(0.0, 1.0);
    let add_markers = a.bool_or("add_markers", false)?;
    let offset = a.opt_f64("offset")?.unwrap_or(0.0);
    let set_tempo = a.bool_or("set_tempo", false)?;

    let info = media_of(app.project(), media_id)?.clone();
    if info.audio_stream(stream).is_none() {
        return Err(format!("Media {media_id} has no audio stream {stream}."));
    }
    let (tempo, beats) = bv_engine::detect_beats_sync(&info, stream, sensitivity)?;
    let offset_tick = Tick::from_seconds_f64(offset);

    let mut markers_added = 0usize;
    let mut tempo_updated = false;
    if (add_markers && !beats.is_empty()) || (set_tempo && tempo.is_some()) {
        let beats_clone = beats.clone();
        app.modify(|p| {
            if add_markers {
                for (i, &b) in beats_clone.iter().enumerate() {
                    let t = (b + offset_tick).max(Tick::ZERO);
                    let id = p.add_marker(t);
                    p.rename_marker(id, format!("Beat {}", i + 1));
                    markers_added += 1;
                }
            }
            if set_tempo
                && let Some(bpm) = tempo
                && bpm.is_finite()
                && bpm > 20.0
            {
                p.settings.tempo.beats_per_minute = bpm.clamp(20.0, 300.0);
                tempo_updated = true;
            }
        });
    }

    let beat_secs: Vec<f64> = beats
        .iter()
        .map(|&b| ((b + offset_tick).max(Tick::ZERO).as_seconds_f64() * 1000.0).round() / 1000.0)
        .collect();
    done(json!({
        "media": media_id,
        "bpm": tempo.map(|t| (t * 100.0).round() / 100.0),
        "count": beat_secs.len(),
        "beats": beat_secs,
        "markers_added": markers_added,
        "tempo_updated": tempo_updated,
    }))
}

fn add_lyric_sequence(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let style = match a.opt_str("style")? {
        Some(s) => LyricStyle::parse(s).ok_or_else(|| format!("Unknown lyric style: {s}"))?,
        None => LyricStyle::Karaoke,
    };
    let theme = match a.opt_str("theme")? {
        Some(s) => MontageTheme::parse(s).ok_or_else(|| format!("Unknown theme: {s}"))?,
        None => MontageTheme::NeonMagenta,
    };
    let font = a.opt_str("font")?.unwrap_or("Impact").to_string();
    let bold = match a.opt_bool("bold")? {
        Some(b) => b,
        None => montage_kit::default_bold_for_font(&font),
    };
    let size = a.opt_f64("size")?.unwrap_or(36.0).clamp(12.0, 110.0);
    let y = a.opt_f64("y")?.unwrap_or(0.24).clamp(0.05, 0.92);
    let glow = a.opt_f64("glow")?.unwrap_or(78.0).clamp(0.0, 200.0);
    let aberration = a.opt_f64("aberration")?.unwrap_or(1.4).clamp(-10.0, 10.0);

    let mut lines: Vec<LyricLine> = Vec::new();
    if let Some(arr) = a.map.get("lines").and_then(Value::as_array) {
        for item in arr {
            let start = item
                .get("start")
                .and_then(Value::as_f64)
                .ok_or_else(|| "Each lyric line needs numeric `start`.".to_string())?;
            let end = item
                .get("end")
                .and_then(Value::as_f64)
                .ok_or_else(|| "Each lyric line needs numeric `end`.".to_string())?;
            let text = item
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| "Each lyric line needs string `text`.".to_string())?;
            if !text.trim().is_empty() && end > start {
                lines.push(LyricLine {
                    start: Tick::from_seconds_f64(start.max(0.0)),
                    end: Tick::from_seconds_f64(end.max(0.0)),
                    text: text.trim().to_string(),
                });
            }
        }
    } else if let Some(lrc) = a.opt_str("lrc")? {
        let markers: Vec<Tick> = app.project().markers.iter().map(|m| m.time).collect();
        lines = montage_kit::parse_lyric_script(lrc, &markers, app.display_time(), 1.8);
    }
    if lines.is_empty() {
        return Err("Provide non-empty `lines` or `lrc`.".into());
    }

    let spec = LyricSequenceSpec {
        lines,
        style,
        theme,
        font,
        bold,
        size,
        location_y: y,
        glow_amount: glow,
        aberration,
    };
    let (track_id, clip_ids) = app.modify(|p| montage_kit::add_lyric_sequence(p, &spec));
    let track_index = app.project().track_index(track_id).unwrap_or(0);
    done(json!({
        "track": track_index,
        "events_created": clip_ids.len(),
        "events": clip_ids.iter().map(|c| c.0).collect::<Vec<_>>(),
        "style": style.label(),
        "theme": theme.label(),
    }))
}

fn add_pip_chorus_drop(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let start_s = a.opt_f64("start")?.ok_or_else(|| "Missing `start`.".to_string())?;
    let end_s = a.opt_f64("end")?.ok_or_else(|| "Missing `end`.".to_string())?;
    if !start_s.is_finite() || !end_s.is_finite() || start_s < 0.0 || end_s <= start_s {
        return Err("`end` must be finite and greater than `start` (>= 0).".into());
    }
    let start = Tick::from_seconds_f64(start_s);
    let end = Tick::from_seconds_f64(end_s);
    let video_track = match a.opt_u64("track")? {
        Some(idx) => Some(track_at(app.project(), idx)?.id),
        None => None,
    };
    let theme = match a.opt_str("theme")? {
        Some(s) => MontageTheme::parse(s).ok_or_else(|| format!("Unknown theme: {s}"))?,
        None => MontageTheme::NeonMagenta,
    };
    let backdrop = match a.opt_str("backdrop")? {
        Some(s) => PipBackdrop::parse(s).ok_or_else(|| format!("Unknown backdrop: {s}"))?,
        None => PipBackdrop::CosmicStars,
    };
    let scale = a.opt_f64("scale")?.unwrap_or(0.72).clamp(0.35, 0.92);
    let tilt_deg = a.opt_f64("tilt_deg")?.unwrap_or(0.0).clamp(-30.0, 30.0);
    let curve_warp = a.bool_or("curve_warp", false)?;
    let drop_shadow = a.bool_or("drop_shadow", true)?;
    let entry_impact = match a.opt_str("entry_impact")? {
        Some("none") => None,
        Some(s) => Some(ImpactStyle::parse(s).ok_or_else(|| format!("Unknown entry_impact: {s}"))?),
        None => Some(ImpactStyle::ZoomBlur),
    };

    let spec = PipDropSpec {
        start,
        end,
        video_track,
        theme,
        scale,
        entry_impact,
        backdrop,
        tilt_deg,
        curve_warp,
        drop_shadow,
    };
    let res = app.modify(|p| montage_kit::add_pip_chorus_drop(p, &spec))?;
    let backdrop_idx = app.project().track_index(res.0).unwrap_or(0);
    done(json!({
        "backdrop_track": backdrop_idx,
        "backdrop": backdrop.label(),
        "affected_events": res.1.iter().map(|c| c.0).collect::<Vec<_>>(),
        "theme": theme.label(),
        "scale": scale,
        "tilt_deg": tilt_deg,
        "curve_warp": curve_warp,
        "drop_shadow": drop_shadow,
    }))
}

fn add_beat_impact(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let style = match a.opt_str("style")? {
        Some(s) => ImpactStyle::parse(s).ok_or_else(|| format!("Unknown style: {s}"))?,
        None => ImpactStyle::ZoomBlur,
    };
    let intensity = a.opt_f64("intensity")?.unwrap_or(1.0).clamp(0.2, 2.5) as f32;
    let at = a.opt_time("at")?;

    let mut targets = Vec::new();
    if let Some(id) = a.opt_u64("event")? {
        targets.push(clip_of(app.project(), id)?.id);
    }
    if let Some(arr) = a.map.get("events").and_then(Value::as_array) {
        for v in arr {
            let id = v
                .as_u64()
                .ok_or_else(|| "Each entry in `events` must be an integer id.".to_string())?;
            targets.push(clip_of(app.project(), id)?.id);
        }
    }
    if targets.is_empty() {
        return Err("Provide `event` or `events`.".into());
    }

    let applied = app.modify(|p| {
        let mut count = 0usize;
        for &cid in &targets {
            if montage_kit::add_beat_impact(p, cid, style, intensity, at) {
                count += 1;
            }
        }
        count
    });
    done(json!({
        "applied": applied,
        "style": style.label(),
        "intensity": intensity,
        "at": at.map(|t| t.as_seconds_f64()),
    }))
}

fn apply_montage_look(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let look_s = a.str("look")?;
    let look = MontageLook::parse(look_s).ok_or_else(|| format!("Unknown look: {look_s}"))?;
    let track = match a.opt_u64("track")? {
        Some(idx) => Some(track_at(app.project(), idx)?.id),
        None => None,
    };
    app.modify(|p| montage_kit::apply_montage_look(p, track, look));
    done(json!({
        "look": look.label(),
        "track": a.opt_u64("track")?,
        "resample": "frame_blend",
    }))
}

fn add_story_card(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let text = a.str("text")?.to_string();
    let start = a.time("start")?;
    let end = a.time("end")?;
    if end <= start {
        return Err("`end` must be greater than `start`.".into());
    }
    let stage = match a.opt_str("stage")? {
        Some(s) => StoryStageStyle::parse(s).ok_or_else(|| format!("Unknown stage: {s}"))?,
        None => StoryStageStyle::WhiteStudio,
    };
    let animation = match a.opt_str("animation")? {
        Some(s) => StoryAnim::parse(s).ok_or_else(|| format!("Unknown animation: {s}"))?,
        None => StoryAnim::TypewriterFade,
    };
    let font = a.opt_str("font")?.unwrap_or("Segoe UI").to_string();
    let size = a.opt_f64("size")?.unwrap_or(40.0).clamp(12.0, 120.0);
    let location_y = a.opt_f64("y")?.map(|v| v.clamp(0.06, 0.94));
    let inset_media = match a.opt_u64("inset_media")? {
        Some(id) => Some(media_of(app.project(), id)?.id),
        None => None,
    };
    let inset_scale = a.opt_f64("inset_scale")?.unwrap_or(0.56).clamp(0.20, 0.90);
    let inset_y = a.opt_f64("inset_y")?.map(|v| v.clamp(0.10, 0.90));
    let iris_wipe_in = a.bool_or("iris_wipe_in", false)?;

    let req = StoryCardRequest {
        text,
        stage,
        start,
        end,
        animation,
        font,
        size,
        location_y,
        inset_media,
        inset_scale,
        inset_y,
        iris_wipe_in,
    };
    let res = app.modify(|p| montage_kit::add_story_card(p, &req))?;
    let p = app.project();
    done(json!({
        "stage": stage.label(),
        "animation": animation.label(),
        "text_track": p.track_index(res.text_track),
        "text_event": res.text_clip.0,
        "backdrop_track": res.backdrop_track.and_then(|t| p.track_index(t)),
        "backdrop_event": res.backdrop_clip.map(|c| c.0),
        "inset_track": res.inset_track.and_then(|t| p.track_index(t)),
        "inset_event": res.inset_clip.map(|c| c.0),
    }))
}

fn add_polaroid_showcase(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let start = a.time("start")?;
    let end = a.time("end")?;
    if end <= start {
        return Err("`end` must be greater than `start`.".into());
    }
    let raw_ids = a.ids("media")?;
    if raw_ids.is_empty() || raw_ids.len() > 3 {
        return Err("`media` must contain 1 to 3 media IDs.".into());
    }
    let mut media = Vec::with_capacity(raw_ids.len());
    for id in raw_ids {
        media.push(media_of(app.project(), id)?.id);
    }
    let layout = match a.opt_str("layout")? {
        Some(s) => PolaroidLayout::parse(s).ok_or_else(|| format!("Unknown layout: {s}"))?,
        None => {
            if media.len() > 1 {
                PolaroidLayout::Shelf3D
            } else {
                PolaroidLayout::HeroCard
            }
        }
    };
    let top_caption = a.opt_str("top_caption")?.map(String::from);
    let bottom_caption = a.opt_str("bottom_caption")?.map(String::from);
    let font = a.opt_str("font")?.unwrap_or("Segoe UI").to_string();

    let req = PolaroidShowcaseRequest {
        media: media.into_iter().map(|m| MediaId(m.0)).collect(),
        start,
        end,
        layout,
        top_caption,
        bottom_caption,
        font,
    };
    let res = app.modify(|p| montage_kit::add_polaroid_showcase(p, &req))?;
    let p = app.project();
    done(json!({
        "layout": layout.label(),
        "backdrop_track": p.track_index(res.backdrop_track),
        "card_tracks": res.card_tracks.iter().filter_map(|&t| p.track_index(t)).collect::<Vec<_>>(),
        "card_events": res.card_clips.iter().map(|c| c.0).collect::<Vec<_>>(),
        "caption_track": res.caption_track.and_then(|t| p.track_index(t)),
        "caption_events": res.caption_clips.iter().map(|c| c.0).collect::<Vec<_>>(),
    }))
}

fn add_punch_zoom(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let cid = clip_of(app.project(), a.u64("event")?)?.id;
    let start = a.time("start")?;
    let end = a.time("end")?;
    if end <= start {
        return Err("`end` must be greater than `start`.".into());
    }
    let zoom = a.opt_f64("zoom")?.unwrap_or(1.85).clamp(1.05, 8.0);
    let x = a.opt_f64("x")?.unwrap_or(0.0).clamp(-1.0, 1.0);
    let y = a.opt_f64("y")?.unwrap_or(0.0).clamp(-1.0, 1.0);
    let ease_secs = a.opt_f64("ease")?.unwrap_or(0.28).clamp(0.05, 2.0);

    let req = PunchZoomRequest {
        clip_id: cid,
        start,
        end,
        zoom,
        x,
        y,
        ease_secs,
    };
    let keyframes = app.modify(|p| montage_kit::add_punch_zoom(p, &req))?;
    done(json!({
        "event": cid.0,
        "keyframes_added": keyframes,
        "zoom": zoom,
        "x": x,
        "y": y,
        "ease": ease_secs,
    }))
}
