//! High-level montage, beat-detection, lyric, and PiP drop tools for AI agents.
//!
//! Shares the exact same `montage_kit` engine used by Regas's GUI dialogs so
//! AI agents can build lyric-synced neon gaming montages in a few deterministic
//! calls instead of hundreds of low-level keyframe operations.

use bv_core::Tick;
use serde_json::{Value, json};

use super::{Args, Kind, Tool, arg, choice, clip_of, media_of, track_at};
use crate::agents::{Outcome, Output};
use crate::app::BananaApp;
use crate::montage_kit::{
    self, ImpactStyle, LyricLine, LyricSequenceSpec, LyricStyle, MontageLook, MontageTheme,
    PipDropSpec,
};

fn done(v: Value) -> Outcome {
    Ok(Output::value(v))
}

pub(super) fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "detect_beats",
            title: "Detect Beats & Tempo",
            description: "Analyze an imported audio or video media item's sound to detect its BPM and exact beat timestamps (in seconds). Optionally adds timeline markers on every detected beat.",
            properties: || {
                json!({
                    "media": arg("integer", "Media id from list_media / import_media."),
                    "stream": arg("integer", "Audio stream index (default 0)."),
                    "sensitivity": arg("number", "Beat sensitivity 0.0–1.0 (default 0.5; higher keeps more beats)."),
                    "add_markers": arg("boolean", "If true, places timeline markers at each detected beat (default false)."),
                    "offset": arg("number", "Timeline offset in seconds to add to beat markers (default 0.0)."),
                })
            },
            required: &["media"],
            kind: Kind::Edit,
            run: detect_beats,
        },
        Tool {
            name: "add_lyric_sequence",
            title: "Add Kinetic / Karaoke Lyrics",
            description: "Create a dedicated glowing Lyrics video track at the top of the timeline with Super Glow + Chromatic Aberration and timed kinetic/karaoke/chorus-pop text events. Pass either `lines` ([{start, end, text}]) or `lrc` (LRC-timestamped or plain lines).",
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
                    "style": choice(&["karaoke", "chorus_pop", "stretched_glow"], "Lyric animation style (default: karaoke)."),
                    "theme": choice(&["neon_magenta", "cyber_cyan", "ultraviolet", "gold_ember"], "Neon glow and highlight palette (default: neon_magenta)."),
                    "font": arg("string", "Font family name (e.g. \"Impact\", \"Press Start 2P\", \"Segoe UI\")."),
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
            description: "Shrink gameplay smoothly into a framed Picture-in-Picture box during [start, end] over an animated cosmic starry/bokeh backdrop track placed below it, with an optional entry beat impact hit.",
            properties: || {
                json!({
                    "start": arg("number", "Chorus drop start time in seconds."),
                    "end": arg("number", "Chorus drop end time in seconds."),
                    "track": arg("integer", "Gameplay video track index (default: top non-lyric video track)."),
                    "theme": choice(&["neon_magenta", "cyber_cyan", "ultraviolet", "gold_ember"], "Cosmic backdrop palette (default: neon_magenta)."),
                    "scale": arg("number", "Framed PiP scale 0.35–0.92 (default 0.72)."),
                    "entry_impact": choice(&["none", "zoom_blur", "kaleidoscope", "neon_flash", "camera_shake", "velocity_ramp"], "Optional hit effect on drop entry (default: zoom_blur)."),
                })
            },
            required: &["start", "end"],
            kind: Kind::Edit,
            run: add_pip_chorus_drop,
        },
        Tool {
            name: "add_beat_impact",
            title: "Add Beat Impact Hit",
            description: "Attach a keyframed beat-impact preset (Zoom Blur Hit, Kaleidoscope Mirror Flash, Neon Glow + RGB Split Flash, Camera Shake, or Velocity Beat Ramp) to one or more video events.",
            properties: || {
                json!({
                    "event": arg("integer", "Single video event id."),
                    "events": {
                        "type": "array",
                        "description": "Multiple video event ids to hit at once.",
                        "items": {"type": "integer"}
                    },
                    "style": choice(&["zoom_blur", "kaleidoscope", "neon_flash", "camera_shake", "velocity_ramp"], "Impact preset (default: zoom_blur)."),
                    "intensity": arg("number", "Intensity multiplier 0.2–2.0 (default 1.0)."),
                })
            },
            required: &[],
            kind: Kind::Edit,
            run: add_beat_impact,
        },
        Tool {
            name: "apply_montage_look",
            title: "Apply Montage Look",
            description: "Apply a balanced montage color/glow look to a video track (or Video Output if omitted) and enable linear-light Frame Blending for smooth high-FPS exports.",
            properties: || {
                json!({
                    "look": choice(&["neon_magenta", "cyber_cyan", "ultraviolet", "clean_high_fps"], "Visual look preset."),
                    "track": arg("integer", "Optional video track index (omit to apply on Video Output)."),
                })
            },
            required: &["look"],
            kind: Kind::Edit,
            run: apply_montage_look,
        },
    ]
}

fn detect_beats(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let media_id = a.u64("media")?;
    let stream = a.opt_u64("stream")?.unwrap_or(0) as u16;
    let sensitivity = a.opt_f64("sensitivity")?.unwrap_or(0.5).clamp(0.0, 1.0);
    let add_markers = a.bool_or("add_markers", false)?;
    let offset = a.opt_f64("offset")?.unwrap_or(0.0);

    let info = media_of(app.project(), media_id)?.clone();
    if info.audio_stream(stream).is_none() {
        return Err(format!("Media {media_id} has no audio stream {stream}."));
    }
    let (tempo, beats) = bv_engine::detect_beats_sync(&info, stream, sensitivity)?;
    let offset_tick = Tick::from_seconds_f64(offset);

    let mut markers_added = 0usize;
    if add_markers && !beats.is_empty() {
        let beats_clone = beats.clone();
        app.modify(|p| {
            for (i, &b) in beats_clone.iter().enumerate() {
                let t = (b + offset_tick).max(Tick::ZERO);
                let id = p.add_marker(t);
                p.rename_marker(id, format!("Beat {}", i + 1));
                markers_added += 1;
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
    let scale = a.opt_f64("scale")?.unwrap_or(0.72).clamp(0.35, 0.92);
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
    };
    let res = app.modify(|p| montage_kit::add_pip_chorus_drop(p, &spec))?;
    let backdrop_idx = app.project().track_index(res.0).unwrap_or(0);
    done(json!({
        "backdrop_track": backdrop_idx,
        "affected_events": res.1.iter().map(|c| c.0).collect::<Vec<_>>(),
        "theme": theme.label(),
        "scale": scale,
    }))
}

fn add_beat_impact(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let style = match a.opt_str("style")? {
        Some(s) => ImpactStyle::parse(s).ok_or_else(|| format!("Unknown style: {s}"))?,
        None => ImpactStyle::ZoomBlur,
    };
    let intensity = a.opt_f64("intensity")?.unwrap_or(1.0).clamp(0.2, 2.5) as f32;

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
            if montage_kit::add_beat_impact(p, cid, style, intensity) {
                count += 1;
            }
        }
        count
    });
    done(json!({
        "applied": applied,
        "style": style.label(),
        "intensity": intensity,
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
