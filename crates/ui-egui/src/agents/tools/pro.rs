//! Pro-grade MCP editing, analysis, keyframing, Pan/Crop, Track Motion,
//! subtitle, preset, font, loudness, ducking, and diagnostics tools.
//!
//! Built directly on top of Regas's native engine scanners (`silence`,
//! `scenes`, `loudness`, `thumbs`, `plugins::own_presets`), creator helpers
//! (`youtuber`), and timeline primitives (`pancrop`, `motion`, `space`,
//! `ducking`, `video_bus`, `caption_files`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bv_core::{Tick, TimeRange};
use bv_engine::Engine;
use bv_ofx::Context;
use bv_timeline::pancrop::PanCropKey;
use bv_timeline::{
    Clip, ClipId, CompositeMode, DuckLevels, Ducking, Effect, EffectKind, EnvelopeKind,
    EnvelopeOwner, Generator, HaloLook, KeyCurve, MediaInfo, MediaSource, PluginFx, PluginKey,
    PluginParam, PluginValue, TrackId, TrackKind,
};
use serde_json::{Map, Value, json};

use super::effects::{chain_of, effect_json, hex_color, index_in, target, target_args};
use super::timeline::{key_curve, key_curve_name};
use super::{Args, Kind, Tool, arg, choice, clip_of, event_json, fps, media_of, secs, track_at};
use crate::agents::{Outcome, Output};
use crate::app::BananaApp;
use crate::i18n::tr;
use crate::youtuber::{
    AspectPreset, build_youtube_chapters, compute_beat_sync_slots, youtube_voice_polish_chain,
};

fn done(v: Value) -> Outcome {
    Ok(Output::value(v))
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn round4(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}

// =============================================================================
// 1. Media probing, audio/video analysis, loudness & diagnostics
// =============================================================================

fn probe_media(_app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let path_str = a.str("path")?;
    let path = Path::new(path_str);
    if !path.exists() {
        return Err(trf!("There is no file {}.", path.display()));
    }
    let info = Engine::probe_file(path_str).map_err(|e| format!("Could not probe media: {e}"))?;
    let mut audio_streams = Vec::new();
    for i in 0..info.audio_stream_count() {
        if let Some(s) = info.audio_stream(i as u16) {
            audio_streams.push(json!({
                "index": i,
                "sample_rate": s.sample_rate.0,
                "channels": s.channels,
            }));
        }
    }
    done(json!({
        "path": path_str,
        "name": info.name,
        "duration": secs(info.duration),
        "still": info.still,
        "has_video": info.video.is_some(),
        "has_audio": !audio_streams.is_empty(),
        "video": info.video.map(|v| json!({
            "width": v.width,
            "height": v.height,
            "frame_rate": fps(v.frame_rate),
            "pixel_aspect": f64::from(v.pixel_aspect.ratio()),
            "spherical": v.spherical,
            "full_range": v.full_range,
        })),
        "audio_stream_count": audio_streams.len(),
        "audio_streams": audio_streams,
    }))
}

/// Polls `Engine::waveform` synchronously until computed or timeout.
fn wait_waveform(
    app: &BananaApp,
    info: &MediaInfo,
    stream: u16,
    timeout_secs: u64,
) -> Result<std::sync::Arc<bv_engine::Waveform>, String> {
    if info.audio_stream(stream).is_none() {
        return Err(format!("Media {} has no audio stream {stream}.", info.id.0));
    }
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    loop {
        if let Some(wf) = app.engine.waveform(info, stream) {
            return Ok(wf);
        }
        if Instant::now() >= deadline {
            return Err("Timed out reading audio waveform.".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Computes complementary kept (speech) intervals from `[span_start, span_end]`
/// after subtracting sorted non-overlapping `silences`.
fn complement_ranges(span_start: Tick, span_end: Tick, silences: &[TimeRange]) -> Vec<TimeRange> {
    let mut speech = Vec::new();
    let mut cur = span_start;
    for r in silences {
        if r.start > cur {
            speech.push(TimeRange::new(cur, r.start - cur));
        }
        if r.end() > cur {
            cur = r.end();
        }
    }
    if cur < span_end {
        speech.push(TimeRange::new(cur, span_end - cur));
    }
    speech
}

fn range_json(r: TimeRange) -> Value {
    json!({
        "start": secs(r.start),
        "end": secs(r.end()),
        "length": secs(r.duration),
    })
}

/// Runs `bv_engine::silence` synchronously on a timeline clip and returns `(rms_db, hop_ms, clip_start, clip_duration)`.
fn scan_clip_silence(
    app: &mut BananaApp,
    clip_id: ClipId,
) -> Result<(Vec<f32>, u32, Tick, Tick), String> {
    app.agent_sync_engine();
    if !app.engine.start_silence_scan(clip_id) {
        return Err(format!("Event {} has no readable audio stream.", clip_id.0));
    }
    let deadline = Instant::now() + Duration::from_secs(120);
    let progress = loop {
        if let Some(p) = app.engine.silence_progress()
            && p.finished
        {
            break p;
        }
        if Instant::now() >= deadline {
            app.engine.cancel_silence_scan();
            return Err("Timed out scanning audio silence.".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    app.engine.cancel_silence_scan();
    if let Some(err) = progress.error {
        return Err(format!("Silence scan failed: {err}"));
    }
    Ok((
        progress.rms_db,
        progress.hop_ms,
        progress.clip_start,
        progress.clip_duration,
    ))
}

fn detect_silence(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let threshold_db = a.opt_f64("threshold_db")?.unwrap_or(-34.0).clamp(-80.0, -5.0) as f32;
    let min_silence_ms = a.opt_u64("min_silence_ms")?.unwrap_or(450).clamp(50, 10_000) as u32;
    let padding_ms = a.opt_u64("padding_ms")?.unwrap_or(80).clamp(0, 1000) as u32;
    let stream = a.opt_u64("stream")?.unwrap_or(0) as u16;

    let (rms_db, hop_ms, span_start, span_dur) = match (a.opt_u64("event")?, a.opt_u64("media")?) {
        (Some(ev), None) => {
            let cid = clip_of(app.project(), ev)?.id;
            scan_clip_silence(app, cid)?
        }
        (None, Some(mid)) => {
            let info = media_of(app.project(), mid)?.clone();
            let wf = wait_waveform(app, &info, stream, 30)?;
            let per_sec = wf.per_second.max(1);
            let hop_ms = (1000 / per_sec).max(1);
            let total_bins = (info.duration.as_seconds_f64() * f64::from(per_sec))
                .ceil()
                .max(1.0) as usize;
            let raw_len = wf.peaks.first().map_or(0, Vec::len);
            let mut db = Vec::with_capacity(total_bins);
            if raw_len > 0 {
                for i in 0..total_bins {
                    let idx = if wf.repeats {
                        i % raw_len
                    } else if i < raw_len {
                        i
                    } else {
                        break;
                    };
                    let peak = wf
                        .peaks
                        .iter()
                        .map(|ch| ch[idx].0.abs().max(ch[idx].1.abs()))
                        .fold(0.0f32, f32::max);
                    // Peak-to-RMS estimate (~ -3 dB for speech/tone)
                    let est_rms = peak * 0.707;
                    let level = if est_rms > 1e-6 {
                        20.0 * est_rms.log10()
                    } else {
                        -120.0
                    };
                    db.push(level);
                }
            }
            (db, hop_ms, Tick::ZERO, info.duration)
        }
        _ => return Err(tr("Give either \"event\" or \"media\".").into()),
    };

    let silences = bv_engine::find_silence_ranges(
        &rms_db,
        hop_ms,
        threshold_db,
        min_silence_ms,
        padding_ms,
        span_start,
        span_dur,
    );
    let speech = complement_ranges(span_start, span_start + span_dur, &silences);
    let total_silence: f64 = silences.iter().map(|r| r.duration.as_seconds_f64()).sum();
    let total_speech: f64 = speech.iter().map(|r| r.duration.as_seconds_f64()).sum();

    done(json!({
        "silence_ranges": silences.iter().copied().map(range_json).collect::<Vec<_>>(),
        "speech_ranges": speech.iter().copied().map(range_json).collect::<Vec<_>>(),
        "silence_count": silences.len(),
        "total_silence_sec": round3(total_silence),
        "total_speech_sec": round3(total_speech),
        "threshold_db": threshold_db,
        "min_silence_ms": min_silence_ms,
        "padding_ms": padding_ms,
    }))
}

fn remove_silence(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let threshold_db = a.opt_f64("threshold_db")?.unwrap_or(-34.0).clamp(-80.0, -5.0) as f32;
    let min_silence_ms = a.opt_u64("min_silence_ms")?.unwrap_or(450).clamp(50, 10_000) as u32;
    let padding_ms = a.opt_u64("padding_ms")?.unwrap_or(80).clamp(0, 1000) as u32;
    let ripple = a.bool_or("ripple", true)?;
    let grouped = a.bool_or("grouped", true)?;

    let target_clips: Vec<ClipId> = if let Some(ev) = a.opt_u64("event")? {
        vec![clip_of(app.project(), ev)?.id]
    } else if let Some(t_idx) = a.opt_u64("track")? {
        let t = track_at(app.project(), t_idx)?;
        if t.kind != TrackKind::Audio {
            return Err(tr("remove_silence requires an audio track or audio event.").into());
        }
        // Reverse chronological order so ripple edits don't shift earlier clips before scanning.
        let mut ids: Vec<ClipId> = t.clips.iter().map(|c| c.id).collect();
        ids.reverse();
        ids
    } else {
        let first = app
            .project()
            .clips()
            .find(|(t, c)| {
                t.kind == TrackKind::Audio
                    && app
                        .project()
                        .media(c.media)
                        .is_some_and(|m| m.audio_stream(c.audio_stream).is_some())
            })
            .map(|(_, c)| c.id);
        match first {
            Some(id) => vec![id],
            None => return Err(tr("No audio event found on the timeline.").into()),
        }
    };

    if target_clips.is_empty() {
        return Err(tr("No audio events found to remove silence from.").into());
    }

    // Scan every target clip before mutating the project so all cuts commit in ONE atomic undo step.
    let mut plan: Vec<(ClipId, TrackId, Vec<TimeRange>)> = Vec::new();
    let mut all_cuts: Vec<TimeRange> = Vec::new();
    for cid in target_clips {
        let Some(tid) = app.project().clip_track(cid).map(|t| t.id) else {
            continue;
        };
        let (rms_db, hop_ms, start, dur) = scan_clip_silence(app, cid)?;
        let cuts = bv_engine::find_silence_ranges(
            &rms_db,
            hop_ms,
            threshold_db,
            min_silence_ms,
            padding_ms,
            start,
            dur,
        );
        if !cuts.is_empty() {
            all_cuts.extend(cuts.iter().copied());
            plan.push((cid, tid, cuts));
        }
    }

    if all_cuts.is_empty() {
        return done(json!({
            "cuts_removed": 0,
            "removed_sec": 0.0,
            "ripple": ripple,
            "grouped": grouped,
            "silence_ranges": [],
        }));
    }

    let removed_sec: f64 = all_cuts.iter().map(|r| r.duration.as_seconds_f64()).sum();
    let cuts_removed = all_cuts.len();

    app.agent_modify(|p| {
        for (_cid, track_id, cuts) in &plan {
            let mut split_points: Vec<Tick> = Vec::with_capacity(cuts.len() * 2);
            for r in cuts {
                split_points.push(r.start);
                split_points.push(r.end());
            }
            split_points.sort();
            split_points.dedup();
            for &pt in &split_points {
                let hit = p
                    .track(*track_id)
                    .and_then(|t| t.clips.iter().find(|c| pt > c.start && pt < c.end()))
                    .map(|c| c.id);
                if let Some(id) = hit {
                    let _ = p.split(id, pt);
                }
            }
            let silent_ids: Vec<ClipId> = p
                .track(*track_id)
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
        }
    });
    app.prune_selection();

    done(json!({
        "cuts_removed": cuts_removed,
        "removed_sec": round3(removed_sec),
        "ripple": ripple,
        "grouped": grouped,
        "silence_ranges": all_cuts.iter().copied().map(range_json).collect::<Vec<_>>(),
    }))
}

fn detect_scenes(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let threshold = a.opt_f64("threshold")?.unwrap_or(0.30).clamp(0.05, 0.95) as f32;
    let sensitivity = ((0.6 - threshold) / 0.5).clamp(0.0, 1.0);
    let add_markers = a.bool_or("add_markers", false)?;
    let offset = Tick::from_seconds_f64(a.opt_f64("offset")?.unwrap_or(0.0));

    app.agent_sync_engine();
    let started = match (a.opt_u64("event")?, a.opt_u64("media")?) {
        (Some(ev), None) => {
            let cid = clip_of(app.project(), ev)?.id;
            app.engine.start_scene_detection(cid, sensitivity)
        }
        (None, Some(mid)) => {
            let info = media_of(app.project(), mid)?.clone();
            let from = a.opt_time("from")?.unwrap_or(Tick::ZERO);
            let to = a.opt_time("to")?.unwrap_or(info.duration);
            if to <= from {
                return Err(tr("\"to\" must be greater than \"from\".").into());
            }
            app.engine
                .start_media_scene_detection(info, TimeRange::from_bounds(from, to), sensitivity)
        }
        _ => return Err(tr("Give either \"media\" or \"event\".").into()),
    };
    if !started {
        return Err(tr("Could not start scene detection (no video stream or empty range).").into());
    }

    let deadline = Instant::now() + Duration::from_secs(120);
    let progress = loop {
        if let Some(p) = app.engine.scene_progress()
            && p.finished
        {
            break p;
        }
        if Instant::now() >= deadline {
            app.engine.cancel_scene_detection();
            return Err("Timed out detecting scenes.".into());
        }
        std::thread::sleep(Duration::from_millis(15));
    };
    app.engine.cancel_scene_detection();
    if let Some(err) = progress.error {
        return Err(format!("Scene detection failed: {err}"));
    }

    let mut markers_added = 0usize;
    if add_markers && !progress.cuts.is_empty() {
        let cuts = progress.cuts.clone();
        app.agent_modify(|p| {
            for (i, &t) in cuts.iter().enumerate() {
                let at = (t + offset).max(Tick::ZERO);
                let id = p.add_marker(at);
                p.rename_marker(id, format!("Scene {}", i + 1));
                markers_added += 1;
            }
        });
    }

    let cuts_secs: Vec<f64> = progress
        .cuts
        .iter()
        .map(|&t| secs((t + offset).max(Tick::ZERO)))
        .collect();
    done(json!({
        "count": cuts_secs.len(),
        "threshold": threshold,
        "cuts": cuts_secs,
        "markers_added": markers_added,
    }))
}

fn run_loudness_scan(
    app: &mut BananaApp,
    range: Option<TimeRange>,
) -> Result<bv_engine::LoudnessProgress, String> {
    app.agent_sync_engine();
    if !app.engine.start_loudness_scan(range) {
        return Err(tr("Timeline is empty — nothing to measure.").into());
    }
    let deadline = Instant::now() + Duration::from_secs(120);
    let progress = loop {
        if let Some(p) = app.engine.loudness_progress()
            && p.finished
        {
            break p;
        }
        if Instant::now() >= deadline {
            app.engine.cancel_loudness_scan();
            return Err("Timed out measuring project loudness.".into());
        }
        std::thread::sleep(Duration::from_millis(15));
    };
    app.engine.cancel_loudness_scan();
    Ok(progress)
}

fn measure_loudness(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let range = match (a.opt_time("from")?, a.opt_time("to")?) {
        (None, None) => None,
        (from, to) => {
            let start = from.unwrap_or(Tick::ZERO);
            let end = to.unwrap_or_else(|| app.project().duration());
            if end <= start {
                return Err(tr("\"to\" must come after \"from\".").into());
            }
            Some(TimeRange::from_bounds(start, end))
        }
    };
    let prog = run_loudness_scan(app, range)?;
    let Some(r) = prog.report else {
        return Err(tr("No loudness report produced.").into());
    };
    let finite_or_null = |x: f64| {
        if x.is_finite() && x > -190.0 {
            json!(round3(x))
        } else {
            Value::Null
        }
    };
    done(json!({
        "integrated_lufs": finite_or_null(r.integrated),
        "true_peak_dbtp": finite_or_null(r.sample_peak),
        "sample_peak_dbfs": finite_or_null(r.sample_peak),
        "lra": finite_or_null(r.range),
        "max_momentary_lufs": finite_or_null(r.max_momentary),
        "max_short_term_lufs": finite_or_null(r.max_short_term),
        "duration_sec": round3(r.duration),
        "silent": !r.integrated.is_finite() || r.integrated <= -70.0,
    }))
}

fn normalize_loudness(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let target_lufs = a.opt_f64("target_lufs")?.unwrap_or(-14.0).clamp(-36.0, -5.0);
    let add_limiter = a.bool_or("add_limiter", true)?;
    let range = match (a.opt_time("from")?, a.opt_time("to")?) {
        (None, None) => None,
        (from, to) => {
            let start = from.unwrap_or(Tick::ZERO);
            let end = to.unwrap_or_else(|| app.project().duration());
            if end <= start {
                return Err(tr("\"to\" must come after \"from\".").into());
            }
            Some(TimeRange::from_bounds(start, end))
        }
    };
    let prog = run_loudness_scan(app, range)?;
    let Some(r) = prog.report else {
        return Err(tr("Could not measure loudness.").into());
    };
    if !r.integrated.is_finite() || r.integrated <= -70.0 {
        return Err(tr("Timeline audio is silent — cannot normalize loudness.").into());
    }
    let delta_db = (target_lufs - r.integrated).clamp(-24.0, 24.0) as f32;
    let mut limiter_added = false;
    let new_master_gain = app.agent_modify(|p| {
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
            limiter_added = true;
        }
        p.master.gain_db
    });
    done(json!({
        "measured_lufs": round3(r.integrated),
        "target_lufs": round3(target_lufs),
        "delta_db": round3(f64::from(delta_db)),
        "master_gain_db": round3(f64::from(new_master_gain)),
        "limiter_added": limiter_added,
    }))
}

fn analyze_audio_peaks(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let media_id = a.u64("media")?;
    let stream = a.opt_u64("stream")?.unwrap_or(0) as u16;
    let buckets = a.opt_u64("buckets")?.unwrap_or(100).clamp(10, 500) as usize;
    let info = media_of(app.project(), media_id)?.clone();
    let from = a.opt_time("from")?.unwrap_or(Tick::ZERO);
    let to = a.opt_time("to")?.unwrap_or(info.duration);
    if to <= from {
        return Err(tr("\"to\" must come after \"from\".").into());
    }
    let wf = wait_waveform(app, &info, stream, 30)?;
    let per_sec = f64::from(wf.per_second.max(1));
    let raw_len = wf.peaks.first().map_or(0, Vec::len);
    let span = (to - from).as_seconds_f64();
    let step = span / buckets as f64;

    let mut out = Vec::with_capacity(buckets);
    let mut max_peak = 0.0f32;
    let mut loudest_at = from.as_seconds_f64();
    let mut rms_sum_sq = 0.0f64;

    for i in 0..buckets {
        let t0 = from.as_seconds_f64() + i as f64 * step;
        let t1 = t0 + step;
        let b0 = (t0 * per_sec).floor().max(0.0) as usize;
        let b1 = ((t1 * per_sec).ceil().max((b0 + 1) as f64)) as usize;
        let mut bucket_peak = 0.0f32;
        let mut sq = 0.0f64;
        let mut n = 0usize;
        if raw_len > 0 {
            for b in b0..b1 {
                let idx = if wf.repeats {
                    b % raw_len
                } else if b < raw_len {
                    b
                } else {
                    break;
                };
                let amp = wf
                    .peaks
                    .iter()
                    .map(|ch| ch[idx].0.abs().max(ch[idx].1.abs()))
                    .fold(0.0f32, f32::max);
                if amp > bucket_peak {
                    bucket_peak = amp;
                }
                let est = f64::from(amp) * 0.707;
                sq += est * est;
                n += 1;
            }
        }
        if bucket_peak > max_peak {
            max_peak = bucket_peak;
            loudest_at = (t0 + t1) * 0.5;
        }
        let rms = if n > 0 { (sq / n as f64).sqrt() } else { 0.0 };
        rms_sum_sq += rms * rms;
        let to_db = |x: f64| {
            if x > 1e-6 {
                round3((20.0 * x.log10()).max(-120.0))
            } else {
                -120.0
            }
        };
        out.push(json!({
            "at": round3(t0),
            "end": round3(t1),
            "peak_db": to_db(f64::from(bucket_peak)),
            "rms_db": to_db(rms),
        }));
    }
    let avg_rms = (rms_sum_sq / buckets as f64).sqrt();
    let max_peak_db = if max_peak > 1e-6 {
        round3((20.0 * f64::from(max_peak).log10()).max(-120.0))
    } else {
        -120.0
    };
    let avg_rms_db = if avg_rms > 1e-6 {
        round3((20.0 * avg_rms.log10()).max(-120.0))
    } else {
        -120.0
    };
    done(json!({
        "media": media_id,
        "stream": stream,
        "from": secs(from),
        "to": secs(to),
        "bucket_count": out.len(),
        "max_peak_db": max_peak_db,
        "avg_rms_db": avg_rms_db,
        "loudest_at": round3(loudest_at),
        "buckets": out,
    }))
}

fn diagnose_project(app: &mut BananaApp, _: &Args<'_>) -> Outcome {
    let p = app.project();
    let mut findings: Vec<Value> = Vec::new();
    let mut offline_media_count = 0usize;

    // 1. Offline / missing media files
    for m in &p.media {
        if let MediaSource::File { path } = &m.source
            && !Path::new(path).exists()
        {
            offline_media_count += 1;
            findings.push(json!({
                "severity": "error",
                "category": "offline_media",
                "media": m.id.0,
                "name": m.name,
                "path": path,
                "message": format!("Media '{}' is offline/missing at {}", m.name, path),
            }));
        }
    }

    // 2. Unintended black gaps across composite video timeline
    let mut video_spans: Vec<(Tick, Tick)> = Vec::new();
    for t in &p.tracks {
        if t.kind != TrackKind::Video || t.muted || t.adjustment {
            continue;
        }
        for c in &t.clips {
            if !c.muted && c.duration > Tick::ZERO {
                let is_adj = p.media(c.media).is_some_and(MediaInfo::is_adjustment);
                if !is_adj {
                    video_spans.push((c.start, c.end()));
                }
            }
        }
    }
    video_spans.sort_by_key(|&(s, e)| (s, e));
    let mut merged: Vec<(Tick, Tick)> = Vec::new();
    for (s, e) in video_spans {
        if let Some(last) = merged.last_mut()
            && s <= last.1
        {
            if e > last.1 {
                last.1 = e;
            }
        } else {
            merged.push((s, e));
        }
    }
    let gap_min = Tick::from_seconds_f64(0.02);
    for pair in merged.windows(2) {
        let gap_start = pair[0].1;
        let gap_end = pair[1].0;
        if gap_end > gap_start && (gap_end - gap_start) >= gap_min {
            findings.push(json!({
                "severity": "warning",
                "category": "black_gap",
                "start": secs(gap_start),
                "end": secs(gap_end),
                "length": secs(gap_end - gap_start),
                "message": format!(
                    "Uncovered black video gap from {:.2}s to {:.2}s ({:.2}s).",
                    gap_start.as_seconds_f64(),
                    gap_end.as_seconds_f64(),
                    (gap_end - gap_start).as_seconds_f64()
                ),
            }));
        }
    }

    // 3. Micro-sliver clips (< 0.1s), high-FPS clips with resample Disable,
    //    and overlapping video clips without transitions.
    let sliver_max = Tick::from_seconds_f64(0.1);
    let project_fps = p.settings.frame_rate.as_f64().max(1.0);
    for (ti, t) in p.tracks.iter().enumerate() {
        let mut sorted: Vec<&Clip> = t.clips.iter().collect();
        sorted.sort_by_key(|c| (c.start, c.id));

        for c in &sorted {
            let name = p.media(c.media).map(|m| m.name.clone()).unwrap_or_default();
            if c.duration < sliver_max {
                findings.push(json!({
                    "severity": "warning",
                    "category": "micro_sliver",
                    "event": c.id.0,
                    "track": ti,
                    "name": name,
                    "start": secs(c.start),
                    "length": secs(c.duration),
                    "message": format!(
                        "Micro-sliver event {} ('{}') on track {} is only {:.3}s long.",
                        c.id.0,
                        name,
                        ti,
                        c.duration.as_seconds_f64()
                    ),
                }));
            }
            if t.kind == TrackKind::Video
                && let Some(m) = p.media(c.media)
                && !m.still
                && let Some(v) = m.video
            {
                let effective_fps = v.frame_rate.as_f64() * c.rate.abs();
                let mode = c.resample.unwrap_or(p.settings.resample);
                if effective_fps > 1.5 * project_fps && mode == bv_timeline::ResampleMode::Disable {
                    findings.push(json!({
                        "severity": "warning",
                        "category": "high_fps_resample_disabled",
                        "event": c.id.0,
                        "track": ti,
                        "name": name,
                        "source_fps": round3(effective_fps),
                        "project_fps": round3(project_fps),
                        "message": format!(
                            "Event {} ('{}') runs at {:.1} fps in a {:.1} fps project with resample disabled; enable resample: \"frame_blend\" for smooth motion.",
                            c.id.0, name, effective_fps, project_fps
                        ),
                    }));
                }
            }
        }

        if t.kind == TrackKind::Video {
            for pair in sorted.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                if b.start < a.end() && !b.has_entrance_transition() {
                    let overlap = a.end() - b.start;
                    findings.push(json!({
                        "severity": "info",
                        "category": "overlap_without_transition",
                        "event_a": a.id.0,
                        "event_b": b.id.0,
                        "track": ti,
                        "overlap": secs(overlap),
                        "message": format!(
                            "Events {} and {} on track {} overlap by {:.2}s with a plain crossfade (no explicit transition effect).",
                            a.id.0,
                            b.id.0,
                            ti,
                            overlap.as_seconds_f64()
                        ),
                    }));
                }
            }
        }
    }

    // 4. YouTube chapter rule warnings (only if project has markers or regions)
    if !p.markers.is_empty() || !p.regions.is_empty() {
        let rep = build_youtube_chapters(p, true, false, "Intro");
        for w in rep.warnings {
            findings.push(json!({
                "severity": "info",
                "category": "youtube_chapters",
                "message": w,
            }));
        }
    }

    let errors = findings.iter().filter(|f| f["severity"] == "error").count();
    let warnings = findings
        .iter()
        .filter(|f| f["severity"] == "warning")
        .count();
    let video_tracks = p
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Video)
        .count();
    let audio_tracks = p
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Audio)
        .count();
    let event_count: usize = p.tracks.iter().map(|t| t.clips.len()).sum();

    done(json!({
        "healthy": errors == 0 && warnings == 0,
        "summary": {
            "duration": secs(p.duration()),
            "tracks": p.tracks.len(),
            "video_tracks": video_tracks,
            "audio_tracks": audio_tracks,
            "events": event_count,
            "media": p.media.len(),
            "offline_media": offline_media_count,
            "markers": p.markers.len(),
            "regions": p.regions.len(),
            "errors": errors,
            "warnings": warnings,
            "total_findings": findings.len(),
        },
        "findings": findings,
    }))
}

// =============================================================================
// 2. Pan/Crop & Track Motion (2D + 3D)
// =============================================================================

fn pan_crop_key_json(k: &PanCropKey, clip_start: Tick, media: [f64; 2]) -> Value {
    let mw = media[0].max(1.0);
    let mh = media[1].max(1.0);
    let zoom = (mw / k.width.abs().max(1e-6)).max(1e-4);
    let x = (k.center[0] / mw - 0.5) * 2.0;
    let y = (k.center[1] / mh - 0.5) * 2.0;
    json!({
        "at": secs(clip_start + k.at),
        "local": secs(k.at),
        "zoom": round4(zoom),
        "x": round4(x),
        "y": round4(y),
        "rotation_deg": round4(k.angle.to_degrees()),
        "flip_h": k.width < 0.0,
        "flip_v": k.height < 0.0,
        "curve": key_curve_name(k.curve),
        "smoothness": round4(k.smoothness),
        "crop": k.crop,
    })
}

fn pan_crop_key_from_obj(
    obj: &Map<String, Value>,
    base: &PanCropKey,
    media: [f64; 2],
    local_at: Tick,
) -> Result<PanCropKey, String> {
    let mw = media[0].max(1.0);
    let mh = media[1].max(1.0);
    let cur_zoom = (mw / base.width.abs().max(1e-6)).max(1e-4);
    let cur_x = (base.center[0] / mw - 0.5) * 2.0;
    let cur_y = (base.center[1] / mh - 0.5) * 2.0;

    let zoom = obj
        .get("zoom")
        .and_then(Value::as_f64)
        .unwrap_or(cur_zoom)
        .clamp(0.1, 20.0);
    let x = obj
        .get("x")
        .and_then(Value::as_f64)
        .unwrap_or(cur_x)
        .clamp(-4.0, 4.0);
    let y = obj
        .get("y")
        .and_then(Value::as_f64)
        .unwrap_or(cur_y)
        .clamp(-4.0, 4.0);
    let rot_deg = obj
        .get("rotation_deg")
        .and_then(Value::as_f64)
        .unwrap_or_else(|| base.angle.to_degrees());
    let flip_h = obj
        .get("flip_h")
        .and_then(Value::as_bool)
        .unwrap_or(base.width < 0.0);
    let flip_v = obj
        .get("flip_v")
        .and_then(Value::as_bool)
        .unwrap_or(base.height < 0.0);
    let curve = obj
        .get("curve")
        .and_then(Value::as_str)
        .map(key_curve)
        .unwrap_or(base.curve);
    let smoothness = obj
        .get("smoothness")
        .and_then(Value::as_f64)
        .unwrap_or(base.smoothness)
        .clamp(0.0, 1.0);
    let crop = match obj.get("crop") {
        Some(Value::Array(arr)) if arr.len() == 4 => {
            let mut c = [0.0f32; 4];
            for (i, v) in arr.iter().enumerate() {
                c[i] = v
                    .as_f64()
                    .ok_or_else(|| "crop must be [left, right, top, bottom] numbers.".to_string())?
                    .clamp(0.0, 1.0) as f32;
            }
            c
        }
        Some(v) if !v.is_null() => {
            return Err("crop must be [left, right, top, bottom] (4 numbers 0..1).".into());
        }
        _ => base.crop,
    };

    let w = (mw / zoom) * if flip_h { -1.0 } else { 1.0 };
    let h = (mh / zoom) * if flip_v { -1.0 } else { 1.0 };
    let center = [mw * (0.5 + x * 0.5), mh * (0.5 + y * 0.5)];
    Ok(PanCropKey {
        at: local_at,
        curve,
        width: w,
        height: h,
        center,
        angle: rot_deg.to_radians(),
        pivot: center,
        smoothness,
        crop,
    })
}

fn get_pan_crop(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let p = app.project();
    let c = clip_of(p, a.u64("event")?)?;
    let place = p
        .clip_place_in(c.id)
        .ok_or_else(|| tr("That event has no media.").to_string())?;
    let at = a.opt_time("at")?.unwrap_or(c.start);
    let current = c.box_at(at, place.media, place.media_aspect);
    let keys: Vec<Value> = c
        .pan_crop
        .keys
        .iter()
        .map(|k| pan_crop_key_json(k, c.start, place.media))
        .collect();
    done(json!({
        "event": c.id.0,
        "at": secs(at),
        "media_size": [place.media[0] as u32, place.media[1] as u32],
        "keep_aspect": c.pan_crop.keep_aspect,
        "fill": c.pan_crop.fill,
        "is_default": c.pan_crop.is_default(),
        "current": pan_crop_key_json(&current, c.start, place.media),
        "keyframes": keys,
    }))
}

fn set_pan_crop(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let p = app.project();
    let c = clip_of(p, a.u64("event")?)?;
    let id = c.id;
    let clip_start = c.start;
    let clip_dur = c.duration;
    let rate = p.settings.frame_rate;
    let place = p
        .clip_place_in(id)
        .ok_or_else(|| tr("That event has no media.").to_string())?;

    let clear = a.bool_or("clear_keyframes", false)?;
    let keep_aspect = a.opt_bool("keep_aspect")?;
    let fill = a.opt_bool("fill")?;
    let batch_kfs = a.get("keyframes").and_then(Value::as_array).cloned();

    // Check if any direct framing params were provided.
    let direct_keys = [
        "zoom",
        "x",
        "y",
        "rotation_deg",
        "flip_h",
        "flip_v",
        "curve",
        "smoothness",
        "crop",
    ];
    let has_direct = direct_keys.iter().any(|k| a.has(k));

    // Pre-build validated direct / batch keys before mutating.
    let mut direct_obj = Map::new();
    for k in direct_keys {
        if let Some(v) = a.get(k) {
            direct_obj.insert(k.to_string(), v.clone());
        }
    }
    let at_opt = a.opt_time("at")?;

    // Validate batch keyframes up front.
    let mut parsed_batch: Vec<(Tick, Map<String, Value>)> = Vec::new();
    if let Some(arr) = &batch_kfs {
        for (i, item) in arr.iter().enumerate() {
            let Some(obj) = item.as_object() else {
                return Err(format!("keyframes[{i}] must be an object."));
            };
            let local = if let Some(loc) = obj.get("local").and_then(Value::as_f64) {
                if loc < 0.0 {
                    return Err(format!("keyframes[{i}].local must be >= 0."));
                }
                rate.snap_nearest(Tick::from_seconds_f64(loc))
                    .clamp(Tick::ZERO, clip_dur)
            } else if let Some(at_s) = obj.get("at").and_then(Value::as_f64) {
                if at_s < 0.0 {
                    return Err(format!("keyframes[{i}].at must be >= 0."));
                }
                let abs_t = rate.snap_nearest(Tick::from_seconds_f64(at_s));
                (abs_t - clip_start).clamp(Tick::ZERO, clip_dur)
            } else {
                return Err(format!("keyframes[{i}] requires numeric \"at\" (or \"local\")."));
            };
            parsed_batch.push((local, obj.clone()));
        }
    }

    app.agent_edit(|proj| -> Result<(), String> {
        let clip = proj
            .clip_mut(id)
            .ok_or_else(|| trf!("There is no event {}.", id.0))?;
        clip.pan_crop.ensure_size(place.media);
        if let Some(ka) = keep_aspect {
            clip.pan_crop.keep_aspect = ka;
        }
        if let Some(fl) = fill {
            clip.pan_crop.fill = fl;
        }
        if clear {
            clip.pan_crop.keys.clear();
        }
        if has_direct {
            let local = match at_opt {
                Some(t) => (rate.snap_nearest(t) - clip_start).clamp(Tick::ZERO, clip_dur),
                None => Tick::ZERO,
            };
            let base = clip.pan_crop.at(local, place.media, place.media_aspect);
            let key = pan_crop_key_from_obj(&direct_obj, &base, place.media, local)?;
            clip.pan_crop
                .set_at(local, key, place.media, (key.curve, key.smoothness));
            if let Some(k) = clip.pan_crop.keys.iter_mut().find(|k| k.at == local) {
                k.curve = key.curve;
                k.smoothness = key.smoothness;
            }
        }
        for (local, obj) in &parsed_batch {
            let base = clip.pan_crop.at(*local, place.media, place.media_aspect);
            let key = pan_crop_key_from_obj(obj, &base, place.media, *local)?;
            clip.pan_crop
                .set_at(*local, key, place.media, (key.curve, key.smoothness));
            if let Some(k) = clip.pan_crop.keys.iter_mut().find(|k| k.at == *local) {
                k.curve = key.curve;
                k.smoothness = key.smoothness;
            }
        }
        Ok(())
    })?;

    get_pan_crop(app, a)
}

fn halo_json(h: &bv_timeline::Halo, at: Tick) -> Value {
    let look = h.at(at);
    json!({
        "enabled": h.on,
        "x": round4(f64::from(look.x)),
        "y": round4(f64::from(look.y)),
        "size": round4(f64::from(look.size)),
        "blur": round4(f64::from(look.blur)),
        "intensity": round4(f64::from(look.intensity)),
        "color": look.color,
    })
}

fn parse_color4(v: &Value) -> Result<[f32; 4], String> {
    match v {
        Value::String(s) => {
            let mut c = hex_color(s).ok_or_else(|| "Color must be \"#rrggbb\" or [r,g,b(,a)].".to_string())?;
            c.resize(4, 1.0);
            Ok([c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32])
        }
        Value::Array(arr) if arr.len() == 3 || arr.len() == 4 => {
            let mut c: Vec<f32> = arr
                .iter()
                .map(|x| x.as_f64().map(|n| n as f32))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| "Color array entries must be numbers 0..1.".to_string())?;
            c.resize(4, 1.0);
            Ok([c[0], c[1], c[2], c[3]])
        }
        _ => Err("Color must be \"#rrggbb\" or [r, g, b(, a)].".into()),
    }
}

fn halo_from_value(v: &Value, default_look: HaloLook) -> Result<(Option<bool>, Option<HaloLook>), String> {
    match v {
        Value::Bool(b) => Ok((Some(*b), None)),
        Value::Object(o) => {
            let enabled = o.get("enabled").and_then(Value::as_bool);
            let mut look = default_look;
            let mut changed = false;
            if let Some(x) = o.get("x").and_then(Value::as_f64) {
                look.x = x as f32;
                changed = true;
            }
            if let Some(y) = o.get("y").and_then(Value::as_f64) {
                look.y = y as f32;
                changed = true;
            }
            if let Some(s) = o.get("size").and_then(Value::as_f64) {
                look.size = (s as f32).clamp(0.1, 4.0);
                changed = true;
            }
            if let Some(b) = o.get("blur").and_then(Value::as_f64) {
                look.blur = (b as f32).clamp(0.0, 1.0);
                changed = true;
            }
            if let Some(i) = o.get("intensity").and_then(Value::as_f64) {
                look.intensity = (i as f32).clamp(0.0, 1.0);
                changed = true;
            }
            if let Some(col) = o.get("color") {
                look.color = parse_color4(col)?;
                changed = true;
            }
            Ok((enabled.or(changed.then_some(true)), changed.then_some(look)))
        }
        _ => Err("shadow/glow must be a boolean or {enabled, x, y, size, blur, intensity, color}.".into()),
    }
}

fn get_track_motion(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let p = app.project();
    let track_idx = a.u64("track")?;
    let t = track_at(p, track_idx)?;
    if t.kind != TrackKind::Video {
        return Err(tr("Track Motion applies to video tracks only.").into());
    }
    let parent = a.bool_or("parent", false)?;
    let at = a.opt_time("at")?.unwrap_or(app.cursor);
    let m = p.track_motion(t.id, parent).cloned().unwrap_or_default();
    let tf = m.transform_at(at);
    let sp = m.space_at(at);
    let is_3d = t.composite_mode.is_three_d() || !m.space.is_default() || !m.space_keys.is_empty();

    done(json!({
        "track": track_idx,
        "parent": parent,
        "at": secs(at),
        "composite_mode": t.composite_mode.name(),
        "is_3d": is_3d,
        "current_2d": {
            "x": round4(f64::from(tf.x)),
            "y": round4(f64::from(tf.y)),
            "scale_x": round4(f64::from(tf.scale)),
            "scale_y": round4(f64::from(tf.scale * tf.stretch)),
            "rot_z": round4(f64::from(tf.rotation_deg)),
        },
        "current_3d": {
            "x": round4(f64::from(sp.x)),
            "y": round4(f64::from(sp.y)),
            "z": round4(f64::from(sp.z)),
            "scale_x": round4(f64::from(sp.width)),
            "scale_y": round4(f64::from(sp.height)),
            "rot_x": round4(f64::from(sp.rotation[0])),
            "rot_y": round4(f64::from(sp.rotation[1])),
            "rot_z": round4(f64::from(sp.rotation[2])),
            "orient_x": round4(f64::from(sp.orientation[0])),
            "orient_y": round4(f64::from(sp.orientation[1])),
            "orient_z": round4(f64::from(sp.orientation[2])),
        },
        "shadow": halo_json(&m.shadow, at),
        "glow": halo_json(&m.glow, at),
        "keyframes": m.keys.iter().map(|k| json!({
            "at": secs(k.at),
            "x": round4(f64::from(k.value.x)),
            "y": round4(f64::from(k.value.y)),
            "scale_x": round4(f64::from(k.value.scale)),
            "scale_y": round4(f64::from(k.value.scale * k.value.stretch)),
            "rot_z": round4(f64::from(k.value.rotation_deg)),
            "curve": key_curve_name(k.curve),
            "smoothness": round4(f64::from(k.smoothness)),
        })).collect::<Vec<_>>(),
        "keyframes_3d": m.space_keys.iter().map(|k| json!({
            "at": secs(k.at),
            "x": round4(f64::from(k.value.x)),
            "y": round4(f64::from(k.value.y)),
            "z": round4(f64::from(k.value.z)),
            "scale_x": round4(f64::from(k.value.width)),
            "scale_y": round4(f64::from(k.value.height)),
            "rot_x": round4(f64::from(k.value.rotation[0])),
            "rot_y": round4(f64::from(k.value.rotation[1])),
            "rot_z": round4(f64::from(k.value.rotation[2])),
            "curve": key_curve_name(k.curve),
        })).collect::<Vec<_>>(),
    }))
}

fn has_3d_fields(o: &Map<String, Value>) -> bool {
    ["z", "rot_x", "rot_y", "orient_x", "orient_y", "orient_z"]
        .iter()
        .any(|k| o.get(*k).is_some_and(|v| !v.is_null()))
}

fn apply_motion_obj(
    m: &mut bv_timeline::TrackMotion,
    at: Tick,
    o: &Map<String, Value>,
    use_3d: bool,
) {
    let curve = o
        .get("curve")
        .and_then(Value::as_str)
        .map(key_curve)
        .unwrap_or(KeyCurve::Smooth);
    let smoothness = o
        .get("smoothness")
        .and_then(Value::as_f64)
        .unwrap_or(0.0)
        .clamp(0.0, 100.0) as f32;

    if use_3d {
        let mut sp = m.space_at(at);
        if let Some(x) = o.get("x").and_then(Value::as_f64) {
            sp.x = x as f32;
        }
        if let Some(y) = o.get("y").and_then(Value::as_f64) {
            sp.y = y as f32;
        }
        if let Some(z) = o.get("z").and_then(Value::as_f64) {
            sp.z = z as f32;
        }
        if let Some(sx) = o.get("scale_x").and_then(Value::as_f64) {
            sp.width = (sx as f32).clamp(0.01, 20.0);
        }
        if let Some(sy) = o.get("scale_y").and_then(Value::as_f64) {
            sp.height = (sy as f32).clamp(0.01, 20.0);
        }
        if let Some(rx) = o.get("rot_x").and_then(Value::as_f64) {
            sp.rotation[0] = rx as f32;
        }
        if let Some(ry) = o.get("rot_y").and_then(Value::as_f64) {
            sp.rotation[1] = ry as f32;
        }
        if let Some(rz) = o
            .get("rot_z")
            .or_else(|| o.get("rotation_deg"))
            .and_then(Value::as_f64)
        {
            sp.rotation[2] = rz as f32;
        }
        if let Some(ox) = o.get("orient_x").and_then(Value::as_f64) {
            sp.orientation[0] = ox as f32;
        }
        if let Some(oy) = o.get("orient_y").and_then(Value::as_f64) {
            sp.orientation[1] = oy as f32;
        }
        if let Some(oz) = o.get("orient_z").and_then(Value::as_f64) {
            sp.orientation[2] = oz as f32;
        }
        m.set_space_at(at, sp, curve);
        if let Some(k) = m.space_keys.iter_mut().find(|k| k.at == at) {
            k.curve = curve;
        }
    } else {
        let mut tf = m.transform_at(at);
        if let Some(x) = o.get("x").and_then(Value::as_f64) {
            tf.x = x as f32;
        }
        if let Some(y) = o.get("y").and_then(Value::as_f64) {
            tf.y = y as f32;
        }
        let cur_sy = tf.scale * tf.stretch;
        let new_sx = o
            .get("scale_x")
            .and_then(Value::as_f64)
            .map(|v| (v as f32).clamp(0.01, 20.0));
        let new_sy = o
            .get("scale_y")
            .and_then(Value::as_f64)
            .map(|v| (v as f32).clamp(0.01, 20.0));
        match (new_sx, new_sy) {
            (Some(sx), Some(sy)) => {
                tf.scale = sx;
                tf.stretch = (sy / sx.max(1e-4)).clamp(0.05, 20.0);
            }
            (Some(sx), None) => {
                tf.scale = sx;
            }
            (None, Some(sy)) => {
                tf.stretch = (sy / tf.scale.max(1e-4)).clamp(0.05, 20.0);
                let _ = cur_sy;
            }
            (None, None) => {}
        }
        if let Some(rz) = o
            .get("rot_z")
            .or_else(|| o.get("rotation_deg"))
            .and_then(Value::as_f64)
        {
            tf.rotation_deg = rz as f32;
        }
        m.set_at(at, tf, (curve, smoothness));
        if let Some(k) = m.keys.iter_mut().find(|k| k.at == at) {
            k.curve = curve;
            k.smoothness = smoothness;
        }
    }
}

fn set_track_motion(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let track_idx = a.u64("track")?;
    let t = track_at(app.project(), track_idx)?;
    if t.kind != TrackKind::Video || t.adjustment {
        return Err(tr("Track Motion applies to non-adjustment video tracks only.").into());
    }
    let tid = t.id;
    let track_is_3d = t.composite_mode.is_three_d();
    let parent = a.bool_or("parent", false)?;
    let clear = a.bool_or("clear", false)?;
    let rate = app.project().settings.frame_rate;
    let at = a
        .opt_time("at")?
        .map_or(Tick::ZERO, |t| rate.snap_nearest(t));

    let shadow_arg = a
        .get("shadow")
        .map(|v| halo_from_value(v, HaloLook::SHADOW))
        .transpose()?;
    let glow_arg = a
        .get("glow")
        .map(|v| halo_from_value(v, HaloLook::GLOW))
        .transpose()?;

    let direct_fields = [
        "x",
        "y",
        "z",
        "scale_x",
        "scale_y",
        "rot_x",
        "rot_y",
        "rot_z",
        "orient_x",
        "orient_y",
        "orient_z",
        "curve",
        "smoothness",
    ];
    let mut direct_obj = Map::new();
    for k in direct_fields {
        if let Some(v) = a.get(k) {
            direct_obj.insert(k.to_string(), v.clone());
        }
    }
    let has_direct = !direct_obj.is_empty();

    let mut batch_kfs: Vec<(Tick, Map<String, Value>)> = Vec::new();
    if let Some(arr) = a.get("keyframes").and_then(Value::as_array) {
        for (i, item) in arr.iter().enumerate() {
            let Some(o) = item.as_object() else {
                return Err(format!("keyframes[{i}] must be an object."));
            };
            let Some(at_s) = o.get("at").and_then(Value::as_f64).filter(|s| *s >= 0.0) else {
                return Err(format!("keyframes[{i}] requires numeric \"at\" (>= 0)."));
            };
            batch_kfs.push((rate.snap_nearest(Tick::from_seconds_f64(at_s)), o.clone()));
        }
    }

    let wants_3d = track_is_3d
        || has_3d_fields(&direct_obj)
        || batch_kfs.iter().any(|(_, o)| has_3d_fields(o));

    app.agent_edit(|p| -> Result<(), bv_timeline::EditError> {
        if clear {
            p.clear_track_motion(tid, parent)?;
        }
        if wants_3d && !track_is_3d && let Some(tr) = p.track_by_id_mut(tid) {
            tr.composite_mode = CompositeMode::ThreeDSourceAlpha;
        }
        if has_direct || !batch_kfs.is_empty() || shadow_arg.is_some() || glow_arg.is_some() {
            let m = p.track_motion_mut(tid, parent)?;
            if has_direct {
                apply_motion_obj(m, at, &direct_obj, wants_3d);
            }
            for (kf_at, o) in &batch_kfs {
                apply_motion_obj(m, *kf_at, o, wants_3d);
            }
            if let Some((enabled, look)) = shadow_arg {
                if let Some(on) = enabled {
                    m.shadow.on = on;
                }
                if let Some(l) = look {
                    m.shadow.set_at(at, l, KeyCurve::Linear);
                }
            }
            if let Some((enabled, look)) = glow_arg {
                if let Some(on) = enabled {
                    m.glow.on = on;
                }
                if let Some(l) = look {
                    m.glow.set_at(at, l, KeyCurve::Linear);
                }
            }
        }
        Ok(())
    })?;

    get_track_motion(app, a)
}

// =============================================================================
// 3. High-level editing: transitions, copy effects, duplicate, close gaps
// =============================================================================

fn insert_transition_between(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let p = app.project();
    let id_a = clip_of(p, a.u64("event_a")?)?.id;
    let id_b = clip_of(p, a.u64("event_b")?)?.id;
    let (ti_a, _) = p
        .find_clip(id_a)
        .ok_or_else(|| trf!("There is no event {}.", id_a.0))?;
    let (ti_b, _) = p
        .find_clip(id_b)
        .ok_or_else(|| trf!("There is no event {}.", id_b.0))?;
    if ti_a != ti_b {
        return Err(tr("event_a and event_b must be on the same track.").into());
    }
    let track_id = p.tracks[ti_a].id;
    let ca = p.clip(id_a).unwrap().clone();
    let cb = p.clip(id_b).unwrap().clone();
    if cb.start < ca.start {
        return Err(tr("event_a must start before event_b.").into());
    }
    let length_s = a.opt_f64("length")?.unwrap_or(0.30).clamp(0.05, 5.0);
    let ripple = a.bool_or("ripple", true)?;
    let rate = p.settings.frame_rate;
    let max_overlap = ca.duration.min(cb.duration) - p.min_clip_duration();
    let overlap = rate
        .snap_nearest(Tick::from_seconds_f64(length_s))
        .min(max_overlap.max(p.min_clip_duration()));

    let fx: Option<PluginFx> = match a.opt_str("effect")? {
        Some(eid) => {
            let info = bv_ofx::registry()
                .info(eid)
                .filter(|i| bv_engine::plugins::transition_context(i).is_some())
                .ok_or_else(|| {
                    trf!(
                        "{} is not a transition: list_available_effects with kind \"transition\" gives them.",
                        eid
                    )
                })?;
            Some(crate::ofx::plugin_fx(&info))
        }
        None => None,
    };

    let desired_b_start = (ca.end() - overlap).max(ca.start + p.min_clip_duration());
    let delta = desired_b_start - cb.start;

    app.agent_modify(|proj| {
        if let Some(track) = proj.track_by_id_mut(track_id) {
            if ripple {
                for clip in &mut track.clips {
                    if clip.id == id_b || (clip.id != id_a && clip.start >= cb.start) {
                        clip.start = (clip.start + delta).max(Tick::ZERO);
                    }
                }
            } else if let Some(clip) = track.clips.iter_mut().find(|c| c.id == id_b) {
                clip.start = desired_b_start;
            }
            if let Some(clip) = track.clips.iter_mut().find(|c| c.id == id_b) {
                clip.fade_in_at_least(overlap);
                if let Some(fx) = fx.clone() {
                    clip.set_transition_plugin(false, Some(fx), false);
                }
            }
            track.clips.sort_by_key(|c| (c.start, c.id));
        }
    });

    let p = app.project();
    let new_b = p.clip(id_b);
    done(json!({
        "event_a": id_a.0,
        "event_b": id_b.0,
        "effect": fx.as_ref().map(|f| f.id.as_str()),
        "length": secs(overlap),
        "overlap_start": secs(desired_b_start),
        "overlap_end": secs(ca.end()),
        "event_b_state": new_b.map(|c| event_json(p, ti_b, c)),
    }))
}

fn copy_effects(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let p = app.project();
    let from_id = clip_of(p, a.u64("from_event")?)?.id;
    let (from_ti, _) = p
        .find_clip(from_id)
        .ok_or_else(|| trf!("There is no event {}.", from_id.0))?;
    let from_kind = p.tracks[from_ti].kind;
    let src = p.clip(from_id).unwrap().clone();
    let include_pan_crop = a.bool_or("include_pan_crop", false)?;
    let replace = a.bool_or("replace", false)?;

    let to_ids_raw = a.ids("to_events")?;
    let mut targets = Vec::with_capacity(to_ids_raw.len());
    for eid in to_ids_raw {
        let cid = clip_of(p, eid)?.id;
        let (ti, _) = p
            .find_clip(cid)
            .ok_or_else(|| trf!("There is no event {}.", eid))?;
        if p.tracks[ti].kind != from_kind {
            return Err(format!(
                "Event {eid} is on a different track kind than source event {}.",
                from_id.0
            ));
        }
        targets.push(cid);
    }

    let fx_count = src.effects.len();
    app.agent_modify(|proj| {
        for &tid in &targets {
            if let Some(dst) = proj.clip_mut(tid) {
                if replace {
                    dst.effects = src.effects.clone();
                } else {
                    dst.effects.extend(src.effects.clone());
                }
                if include_pan_crop && from_kind == TrackKind::Video {
                    dst.pan_crop = src.pan_crop.clone();
                    dst.pan_crop_at = src.pan_crop_at.min(dst.effects.len());
                }
            }
        }
    });

    done(json!({
        "from_event": from_id.0,
        "to_events": targets.iter().map(|c| c.0).collect::<Vec<_>>(),
        "effects_copied": fx_count,
        "pan_crop_copied": include_pan_crop && from_kind == TrackKind::Video,
        "replace": replace,
    }))
}

fn duplicate_event(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let p = app.project();
    let src_id = clip_of(p, a.u64("event")?)?.id;
    let (src_ti, _) = p
        .find_clip(src_id)
        .ok_or_else(|| trf!("There is no event {}.", src_id.0))?;
    let src = p.clip(src_id).unwrap().clone();
    let src_kind = p.tracks[src_ti].kind;
    let dest_ti = a.opt_u64("track")?.unwrap_or(src_ti as u64);
    let dest_track = track_at(p, dest_ti)?;
    if dest_track.kind != src_kind {
        return Err(tr("Destination track must have the same kind (video/audio) as the source event.").into());
    }
    let dest_track_id = dest_track.id;
    let at = p.settings.frame_rate.snap_nearest(a.time("at")?);
    let clone_media = a.bool_or("clone_media", false)?;

    let new_id = app.agent_edit(|proj| -> Result<ClipId, String> {
        let media_id = if clone_media {
            let info = proj
                .media(src.media)
                .cloned()
                .ok_or_else(|| trf!("There is no media {}.", src.media.0))?;
            proj.add_media(info)
        } else {
            src.media
        };
        let created = match src_kind {
            TrackKind::Video => proj.insert_media(media_id, at, Some(dest_track_id), None),
            TrackKind::Audio => proj.insert_media(media_id, at, None, Some(dest_track_id)),
        }
        .map_err(|e| e.to_string())?;
        let primary = *created
            .first()
            .ok_or_else(|| "Could not duplicate event.".to_string())?;
        // Remove any extra audio stream clips auto-spawned for multi-stream files.
        if created.len() > 1 {
            let extras = created[1..].to_vec();
            let _ = proj.delete_events(&extras, false, false);
        }
        if let Some(dst) = proj.clip_mut(primary) {
            let mut cloned = src.clone();
            cloned.id = primary;
            cloned.media = media_id;
            cloned.start = at;
            cloned.group = None;
            if clone_media && let Some(take) = cloned.takes.get_mut(cloned.active_take) {
                take.media = media_id;
            }
            *dst = cloned;
        }
        if let Some(t) = proj.track_by_id_mut(dest_track_id) {
            t.clips.sort_by_key(|c| (c.start, c.id));
        }
        Ok(primary)
    })?;

    let p = app.project();
    let (ti, _) = p
        .find_clip(new_id)
        .ok_or_else(|| "Duplicated event disappeared.".to_string())?;
    done(event_json(p, ti, p.clip(new_id).unwrap()))
}

fn close_gaps(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let track_idx = a.u64("track")?;
    let tid = track_at(app.project(), track_idx)?.id;
    let from = a.opt_time("from")?;
    let to = a.opt_time("to")?;

    let (gaps_closed, total_removed) = app.agent_modify(|p| {
        let Some(t) = p.track_by_id_mut(tid) else {
            return (0usize, Tick::ZERO);
        };
        t.clips.sort_by_key(|c| (c.start, c.id));
        let mut closed = 0usize;
        let mut removed = Tick::ZERO;
        let mut prev_end: Option<Tick> = None;
        for c in &mut t.clips {
            if from.is_some_and(|f| c.end() <= f) || to.is_some_and(|e| c.start >= e) {
                continue;
            }
            if let Some(pe) = prev_end {
                if c.start > pe {
                    let gap = c.start - pe;
                    c.start = pe;
                    closed += 1;
                    removed += gap;
                }
                prev_end = Some(pe.max(c.end()));
            } else {
                prev_end = Some(c.end());
            }
        }
        t.clips.sort_by_key(|c| (c.start, c.id));
        (closed, removed)
    });

    done(json!({
        "track": track_idx,
        "gaps_closed": gaps_closed,
        "time_removed": secs(total_removed),
    }))
}

// =============================================================================
// 4. Effect presets & system fonts
// =============================================================================

fn list_effect_presets(_app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let id = a.str("effect")?;
    let presets = bv_engine::plugins::own_presets(id);
    done(json!({
        "effect": id,
        "count": presets.len(),
        "presets": presets.iter().map(|p| json!({
            "name": p.name,
            "param_count": p.values.len(),
            "params": p.values.iter().map(|(k, _)| *k).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    }))
}

fn apply_effect_preset(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let preset_name = a.str("preset")?;
    let generated = a.bool_or("generated", false)?;

    if generated {
        let eid = a.u64("event")?;
        let c = clip_of(app.project(), eid)?;
        let mid = c.media;
        let fx_id = match app.project().media(mid).map(|m| &m.source) {
            Some(MediaSource::Generated(Generator::Plugin(fx))) => fx.id.clone(),
            _ => return Err(tr("That event's media is not a plug-in generator.").into()),
        };
        let vals = crate::presets::builtin_plugin_named(&fx_id, |n| {
            n.eq_ignore_ascii_case(preset_name)
        })
        .ok_or_else(|| {
            trf!(
                "No built-in preset \"{}\" for {} (use list_effect_presets).",
                preset_name,
                fx_id
            )
        })?;
        app.agent_modify(|p| {
            if let Some(m) = p.media.iter_mut().find(|m| m.id == mid)
                && let MediaSource::Generated(Generator::Plugin(fx)) = &mut m.source
            {
                for (k, v) in vals {
                    fx.params.insert(k, v);
                }
            }
        });
        return done(json!({
            "event": eid,
            "effect": fx_id,
            "preset": preset_name,
            "applied": true,
        }));
    }

    let t = target(app, a)?;
    let mut chain = chain_of(app, t)?;
    let idx = index_in(&chain, a)?;
    let Some(fx) = chain[idx].plugin.as_deref_mut() else {
        return Err(tr("Built-in presets apply to OpenFX plug-in effects.").into());
    };
    let fx_id = fx.id.clone();
    let vals =
        crate::presets::builtin_plugin_named(&fx_id, |n| n.eq_ignore_ascii_case(preset_name))
            .ok_or_else(|| {
                trf!(
                    "No built-in preset \"{}\" for {} (use list_effect_presets).",
                    preset_name,
                    fx_id
                )
            })?;
    for (k, v) in vals {
        fx.params.insert(k, v);
    }
    app.agent_modify(|p| t.set_chain(p, chain));
    let chain = chain_of(app, t)?;
    done(effect_json(app.project(), t, idx, &chain[idx], app.cursor))
}

fn list_fonts(_app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let search = a.opt_str("search")?.map(str::to_lowercase);
    let mut fonts: Vec<String> = bv_ofx::registry()
        .info(bv_engine::plugins::TITLES_ID)
        .and_then(|info| info.context(Context::Generator).cloned())
        .and_then(|ctx| ctx.params.into_iter().find(|p| p.name == "font"))
        .map(|p| p.options)
        .unwrap_or_default();
    if let Some(q) = search {
        fonts.retain(|f| f.to_lowercase().contains(&q));
    }
    done(json!({
        "count": fonts.len(),
        "fonts": fonts,
    }))
}

// =============================================================================
// 5. Subtitles (SRT / VTT / CSV import & SRT export)
// =============================================================================

/// Parses timestamp `HH:MM:SS,mmm`, `HH:MM:SS.mmm`, `MM:SS.mmm`, or numeric seconds.
fn parse_sub_time(s: &str) -> Option<Tick> {
    let s = s.trim().split_whitespace().next()?;
    if let Ok(sec) = s.parse::<f64>()
        && sec >= 0.0
        && sec.is_finite()
    {
        return Some(Tick::from_seconds_f64(sec));
    }
    let (whole, frac) = match s.rfind([',', '.']) {
        Some(i) => (&s[..i], &s[i + 1..]),
        None => (s, ""),
    };
    let mut secs_total = 0.0f64;
    for part in whole.split(':') {
        let v: f64 = part.trim().parse().ok()?;
        secs_total = secs_total * 60.0 + v;
    }
    if !frac.is_empty() {
        let v: f64 = frac.parse().ok()?;
        secs_total += v / 10f64.powi(frac.len() as i32);
    }
    Some(Tick::from_seconds_f64(secs_total.max(0.0)))
}

fn strip_sub_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        match rest[i..].find('>') {
            Some(j) => rest = &rest[i + j + 1..],
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

fn parse_srt_vtt(text: &str) -> Vec<(Tick, Tick, String)> {
    let text = text.trim_start_matches('\u{feff}');
    let lines: Vec<&str> = text.lines().collect();
    let mut cues = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim();
        i += 1;
        let Some((lhs, rhs)) = line.split_once("-->") else {
            continue;
        };
        let (Some(start), Some(end)) = (parse_sub_time(lhs), parse_sub_time(rhs)) else {
            continue;
        };
        let mut body = Vec::new();
        while i < lines.len() && !lines[i].trim().is_empty() {
            let cleaned = strip_sub_tags(lines[i].trim());
            if !cleaned.is_empty() {
                body.push(cleaned);
            }
            i += 1;
        }
        let joined = body.join("\n").trim().to_string();
        if !joined.is_empty() && end > start {
            cues.push((start, end, joined));
        }
    }
    cues
}

fn parse_csv_subs(text: &str) -> Vec<(Tick, Tick, String)> {
    let text = text.trim_start_matches('\u{feff}');
    let mut cues = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(3, ',');
        let (Some(a), Some(b), Some(c)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let (Some(start), Some(end)) = (parse_sub_time(a), parse_sub_time(b)) else {
            continue; // Skips header rows like `start,end,text`
        };
        let caption = c.trim().trim_matches('"').replace("\\n", "\n");
        if !caption.is_empty() && end > start {
            cues.push((start, end, caption));
        }
    }
    cues
}

fn import_subtitles(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let (content, ext_hint) = match (a.opt_str("path")?, a.opt_str("text")?) {
        (Some(p), None) => {
            let path = Path::new(p);
            if !path.exists() {
                return Err(trf!("There is no file {}.", path.display()));
            }
            let bytes = std::fs::read(path).map_err(|e| format!("Could not read subtitles: {e}"))?;
            let decoded = bv_timeline::caption_files::decode(&bytes);
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("srt")
                .to_ascii_lowercase();
            (decoded, ext)
        }
        (None, Some(t)) => (t.to_string(), "auto".to_string()),
        _ => return Err(tr("Give either \"path\" (file on disk) or \"text\" (inline SRT/VTT/CSV).").into()),
    };

    let format = a.opt_str("format")?.unwrap_or("auto").to_ascii_lowercase();
    let effective = if format == "auto" {
        if ext_hint == "csv" || (!content.contains("-->") && content.contains(',')) {
            "csv"
        } else {
            "srt"
        }
    } else {
        format.as_str()
    };

    let cues = match effective {
        "csv" => parse_csv_subs(&content),
        _ => parse_srt_vtt(&content),
    };
    if cues.is_empty() {
        return Err(tr("No valid subtitle cues found.").into());
    }

    let track_name = a.opt_str("track_name")?.unwrap_or("Subtitles").to_string();
    let font = a.opt_str("font")?.unwrap_or("Segoe UI").to_string();
    let size = a.opt_f64("size")?.unwrap_or(28.0).clamp(8.0, 120.0);
    let color = match a.get("color") {
        Some(v) => parse_color4(v)?,
        None => [1.0, 1.0, 1.0, 1.0],
    };
    let outline_color = match a.get("outline_color") {
        Some(v) => parse_color4(v)?,
        None => [0.0, 0.0, 0.0, 0.95],
    };
    let outline_width = a.opt_f64("outline_width")?.unwrap_or(4.0).clamp(0.0, 20.0);
    let shadow = a.bool_or("shadow", true)?;
    let y = a.opt_f64("y")?.unwrap_or(0.14).clamp(0.05, 0.95);
    let animation = a.opt_str("animation")?.unwrap_or("none");
    let offset = Tick::from_seconds_f64(a.opt_f64("offset")?.unwrap_or(0.0));

    let num = |v: Vec<f64>| PluginParam {
        value: PluginValue::Num(v),
        keys: Vec::new(),
    };
    let txt = |s: &str| PluginParam {
        value: PluginValue::Text(s.to_string()),
        keys: Vec::new(),
    };

    let (track_id, created_ids) = app.agent_modify(|p| {
        let tid = p
            .tracks
            .iter()
            .find(|t| t.kind == TrackKind::Video && t.name == track_name)
            .map(|t| t.id)
            .unwrap_or_else(|| {
                let id = p.insert_track_at(TrackKind::Video, 0);
                if let Some(t) = p.track_by_id_mut(id) {
                    t.name = track_name.clone();
                }
                id
            });
        let rate = p.settings.frame_rate;
        let min_dur = p.min_clip_duration();
        let mut ids = Vec::with_capacity(cues.len());
        for (start, end, caption) in &cues {
            let at = rate.snap_nearest((*start + offset).max(Tick::ZERO));
            let dur = rate.snap_nearest(*end - *start).max(min_dur);
            let mut params = BTreeMap::new();
            params.insert("text".into(), txt(caption));
            params.insert("font".into(), txt(&font));
            params.insert("size".into(), num(vec![size]));
            params.insert("bold".into(), num(vec![1.0]));
            params.insert("justification".into(), num(vec![1.0]));
            params.insert("anchor".into(), num(vec![7.0]));
            params.insert("location".into(), num(vec![0.5, y]));
            params.insert(
                "textColor".into(),
                num(color.iter().map(|&c| f64::from(c)).collect()),
            );
            params.insert("outlineWidth".into(), num(vec![outline_width]));
            params.insert(
                "outlineColor".into(),
                num(outline_color.iter().map(|&c| f64::from(c)).collect()),
            );
            params.insert("shadowEnable".into(), num(vec![if shadow { 1.0 } else { 0.0 }]));
            if shadow {
                params.insert("shadowBlur".into(), num(vec![0.15]));
                params.insert("shadowOffsetY".into(), num(vec![0.06]));
            }
            if animation == "pop" {
                let pop_end = Tick::from_seconds_f64(0.10).min(dur);
                params.insert(
                    "scale".into(),
                    PluginParam {
                        value: PluginValue::Num(vec![1.0]),
                        keys: vec![
                            PluginKey::new(Tick::ZERO, PluginValue::Num(vec![0.84]), KeyCurve::Fast),
                            PluginKey::new(pop_end, PluginValue::Num(vec![1.0]), KeyCurve::Smooth),
                        ],
                    },
                );
            }
            let fx = PluginFx {
                id: bv_engine::plugins::TITLES_ID.to_string(),
                version: [2, 0],
                name: "Titles & Text".to_string(),
                params,
            };
            let info = MediaInfo::generated(Generator::Plugin(Box::new(fx)), &p.settings);
            let mid = p.add_media(info);
            if let Ok(placed) = p.insert_media(mid, at, Some(tid), None)
                && let Some(&cid) = placed.first()
            {
                let _ = p.set_clip_duration(cid, dur);
                if animation == "fade" {
                    let f = Tick::from_seconds_f64(0.08).min(Tick(dur.0 / 3));
                    let _ = p.set_fades(cid, Some(f), Some(f));
                }
                ids.push(cid);
            }
        }
        (tid, ids)
    });

    let track_idx = app.project().track_index(track_id).unwrap_or(0);
    done(json!({
        "track": track_idx,
        "track_name": track_name,
        "count": created_ids.len(),
        "events": created_ids.iter().map(|c| c.0).collect::<Vec<_>>(),
    }))
}

fn export_subtitles(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let p = app.project();
    let from_markers = a.bool_or("from_markers", false)?;
    let mut spans: Vec<(Tick, Tick, String)> = Vec::new();

    if from_markers {
        for r in &p.regions {
            let label = r.name.trim();
            if !label.is_empty() {
                spans.push((r.range.start, r.range.end(), label.to_string()));
            }
        }
        let mut sorted_markers: Vec<_> = p.markers.iter().collect();
        sorted_markers.sort_by_key(|m| m.time);
        for (i, m) in sorted_markers.iter().enumerate() {
            let label = m.name.trim();
            if label.is_empty() {
                continue;
            }
            let end = sorted_markers
                .get(i + 1)
                .map(|n| n.time)
                .unwrap_or_else(|| (m.time + Tick::from_seconds(2)).min(p.duration().max(m.time + Tick::from_seconds(2))));
            if end > m.time {
                spans.push((m.time, end, label.to_string()));
            }
        }
    } else {
        let track_filter = a.opt_u64("track")?;
        if let Some(ti) = track_filter {
            track_at(p, ti)?;
        }
        // Prefer an explicit track, else a track named Subtitles/Lyrics, else any video track with TitlesText.
        let candidate_tracks: Vec<usize> = if let Some(ti) = track_filter {
            vec![ti as usize]
        } else {
            let named: Vec<usize> = p
                .tracks
                .iter()
                .enumerate()
                .filter(|(_, t)| {
                    t.kind == TrackKind::Video
                        && (t.name.eq_ignore_ascii_case("subtitles")
                            || t.name.eq_ignore_ascii_case("captions")
                            || t.name.to_ascii_lowercase().starts_with("lyrics"))
                })
                .map(|(i, _)| i)
                .collect();
            if !named.is_empty() {
                named
            } else {
                p.tracks
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| t.kind == TrackKind::Video)
                    .map(|(i, _)| i)
                    .collect()
            }
        };
        for ti in candidate_tracks {
            for c in &p.tracks[ti].clips {
                if let Some(m) = p.media(c.media)
                    && let MediaSource::Generated(Generator::Plugin(fx)) = &m.source
                    && fx.id == bv_engine::plugins::TITLES_ID
                    && let Some(tp) = fx.params.get("text")
                    && let PluginValue::Text(ref t) = tp.value
                {
                    let trimmed = t.trim();
                    if !trimmed.is_empty() {
                        spans.push((c.start, c.end(), trimmed.to_string()));
                    }
                }
            }
        }
    }

    spans.sort_by_key(|(s, e, _)| (*s, *e));
    let srt = bv_timeline::caption_files::write_srt(&spans, Tick::ZERO);
    let path_out = match a.opt_str("path")? {
        Some(p_str) => {
            let path = PathBuf::from(p_str);
            let overwrite = a.bool_or("overwrite", false)?;
            if path.exists() && !overwrite {
                return Err(trf!(
                    "{} exists: give \"overwrite\": true to write over it.",
                    path.display()
                ));
            }
            crate::safe_file::save(&path, srt.as_bytes())
                .map_err(|e| trf!("Could not save: {}", e))?;
            Some(path.to_string_lossy().into_owned())
        }
        None => None,
    };

    done(json!({
        "count": spans.len(),
        "path": path_out,
        "srt": srt,
    }))
}

// =============================================================================
// 6. Creator helpers: chapters, voice polish, aspect ratio, beat sync, ducking, video bus
// =============================================================================

fn youtube_chapters(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let include_regions = a.bool_or("include_regions", true)?;
    let auto_zero_intro = a.bool_or("auto_zero_intro", true)?;
    let intro_label = a.opt_str("intro_label")?.unwrap_or("Intro");
    let rep = build_youtube_chapters(app.project(), include_regions, auto_zero_intro, intro_label);
    done(json!({
        "count": rep.count,
        "valid": rep.warnings.is_empty(),
        "warnings": rep.warnings,
        "text": rep.text,
    }))
}

fn apply_voice_polish(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let chain = youtube_voice_polish_chain();
    let names: Vec<&str> = chain.iter().map(|e| e.kind.name()).collect();
    if let Some(ev) = a.opt_u64("event")? {
        let cid = clip_of(app.project(), ev)?.id;
        let is_audio = app
            .project()
            .clip_track(cid)
            .is_some_and(|t| t.kind == TrackKind::Audio);
        if !is_audio {
            return Err(tr("Voice Polish applies to audio events or audio tracks.").into());
        }
        app.agent_modify(|p| {
            if let Some(c) = p.clip_mut(cid) {
                c.effects.extend(chain);
            }
        });
        return done(json!({
            "event": cid.0,
            "effects_added": names,
        }));
    }

    let tid = if let Some(t_idx) = a.opt_u64("track")? {
        let t = track_at(app.project(), t_idx)?;
        if t.kind != TrackKind::Audio {
            return Err(tr("Voice Polish applies to audio tracks only.").into());
        }
        t.id
    } else {
        app.project()
            .tracks
            .iter()
            .find(|t| t.kind == TrackKind::Audio)
            .map(|t| t.id)
            .ok_or_else(|| tr("No audio track found in the project.").to_string())?
    };

    app.agent_modify(|p| {
        if let Some(t) = p.track_by_id_mut(tid) {
            t.effects.extend(chain);
        }
    });
    let idx = app.project().track_index(tid).unwrap_or(0);
    done(json!({
        "track": idx,
        "effects_added": names,
    }))
}

fn switch_aspect_preset(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let name = a.str("preset")?;
    let preset = match name {
        "1080p60" => AspectPreset::YouTube1080p60,
        "4k60" => AspectPreset::YouTube4k60,
        "shorts_9_16" => AspectPreset::Shorts1080x1920p60,
        "square_1_1" => AspectPreset::Square1080p60,
        _ => {
            return Err(trf!(
                "Unknown preset \"{}\": use 1080p60, 4k60, shorts_9_16 or square_1_1.",
                name
            ));
        }
    };
    app.apply_aspect_preset(preset);
    let s = &app.project().settings;
    done(json!({
        "preset": name,
        "label": preset.label(),
        "width": s.width,
        "height": s.height,
        "frame_rate": fps(s.frame_rate),
    }))
}

fn beat_shake_effect(strength: f32) -> Effect {
    let s = f64::from(strength.clamp(1.0, 16.0));
    let decay = Tick::from_seconds_f64(0.22);
    let key_param = |peak: f64| PluginParam {
        value: PluginValue::Num(vec![0.0]),
        keys: vec![
            PluginKey::new(Tick::ZERO, PluginValue::Num(vec![peak]), KeyCurve::Smooth),
            PluginKey::new(decay, PluginValue::Num(vec![0.0]), KeyCurve::Smooth),
        ],
    };
    let fixed = |v: f64| PluginParam {
        value: PluginValue::Num(vec![v]),
        keys: Vec::new(),
    };
    let mut params = BTreeMap::new();
    params.insert("style".into(), fixed(1.0));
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

fn beat_sync_clips(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let beats_per_cut = a.opt_u64("beats_per_cut")?.unwrap_or(2).clamp(1, 16) as usize;
    let crossfade_s = a.opt_f64("crossfade")?.unwrap_or(0.08).clamp(0.0, 1.0);
    let from_cursor = a.bool_or("from_cursor", false)?;
    let add_shake = a.bool_or("add_shake", false)?;
    let shake_strength = a.opt_f64("shake_strength")?.unwrap_or(5.5).clamp(1.0, 16.0) as f32;

    let p = app.project();
    let cursor = app.cursor;
    let mut beats: Vec<Tick> = p
        .markers
        .iter()
        .map(|m| m.time)
        .filter(|&t| !from_cursor || t >= cursor)
        .collect();
    beats.sort();
    beats.dedup();
    if beats.len() < 2 {
        return Err(tr("Need at least 2 project markers to beat-sync clips (run detect_beats with add_markers: true first).").into());
    }

    let clips: Vec<ClipId> = if a.has("events") {
        let mut list = Vec::new();
        for id in a.ids("events")? {
            let c = clip_of(p, id)?;
            if p.clip_track(c.id).is_none_or(|t| t.kind != TrackKind::Video) {
                return Err(format!("Event {id} is not a video event."));
            }
            list.push(c.id);
        }
        list
    } else if let Some(ti) = a.opt_u64("track")? {
        let t = track_at(p, ti)?;
        if t.kind != TrackKind::Video {
            return Err(tr("beat_sync_clips requires a video track.").into());
        }
        let mut sorted: Vec<(Tick, ClipId)> = t.clips.iter().map(|c| (c.start, c.id)).collect();
        sorted.sort_by_key(|(s, _)| *s);
        sorted.into_iter().map(|(_, id)| id).collect()
    } else {
        let Some(t) = p
            .tracks
            .iter()
            .find(|t| t.kind == TrackKind::Video && !t.name.starts_with("Lyrics"))
        else {
            return Err(tr("No video track found.").into());
        };
        let mut sorted: Vec<(Tick, ClipId)> = t.clips.iter().map(|c| (c.start, c.id)).collect();
        sorted.sort_by_key(|(s, _)| *s);
        sorted.into_iter().map(|(_, id)| id).collect()
    };

    if clips.is_empty() {
        return Err(tr("No video events found to beat-sync.").into());
    }

    let slots = compute_beat_sync_slots(
        &beats,
        clips.len(),
        beats_per_cut,
        Tick::from_seconds_f64(crossfade_s),
        p.min_clip_duration(),
    );
    if slots.is_empty() {
        return Err(tr("Not enough beat markers for the requested beats_per_cut.").into());
    }

    let shake = add_shake.then(|| beat_shake_effect(shake_strength));
    let synced_ids: Vec<ClipId> = clips.iter().copied().take(slots.len()).collect();
    app.agent_modify(|proj| {
        let min_dur = proj.min_clip_duration();
        for (cid, (start, dur)) in synced_ids.iter().copied().zip(slots.into_iter()) {
            if let Some(c) = proj.clip_mut(cid) {
                c.start = start;
                c.duration = dur.max(min_dur);
                if let Some(fx) = &shake {
                    c.effects.push(fx.clone());
                }
            }
        }
        for t in &mut proj.tracks {
            if t.kind == TrackKind::Video {
                t.clips.sort_by_key(|c| (c.start, c.id));
            }
        }
    });

    done(json!({
        "synced": synced_ids.len(),
        "beats_used": beats.len(),
        "beats_per_cut": beats_per_cut,
        "crossfade": crossfade_s,
        "add_shake": add_shake,
        "events": synced_ids.iter().map(|c| c.0).collect::<Vec<_>>(),
    }))
}

fn configure_ducking(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let clear = a.bool_or("clear", false)?;
    let floor_db = a.opt_f64("floor_db")?.unwrap_or(-12.0).clamp(-60.0, 0.0) as f32;
    let peak = a.opt_f64("peak")?.unwrap_or(0.0).clamp(0.0, 1.0) as f32;

    if clear {
        let controller = a.opt_u64("controller_track")?;
        let listeners = if a.has("listener_tracks") {
            Some(a.ids("listener_tracks")?)
        } else {
            None
        };
        let p = app.project();
        let ctrl_id = controller.map(|i| track_at(p, i).map(|t| t.id)).transpose()?;
        let list_ids: Option<Vec<TrackId>> = listeners
            .map(|ls| {
                ls.into_iter()
                    .map(|i| track_at(p, i).map(|t| t.id))
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()?;
        app.agent_modify(|proj| {
            if ctrl_id.is_none() && list_ids.is_none() {
                for t in &mut proj.tracks {
                    t.ducking = None;
                    t.duck_listener = false;
                }
            } else {
                if let Some(cid) = ctrl_id
                    && let Some(t) = proj.track_by_id_mut(cid)
                {
                    t.ducking = None;
                }
                if let Some(lids) = &list_ids {
                    for &lid in lids {
                        if let Some(t) = proj.track_by_id_mut(lid) {
                            t.duck_listener = false;
                        }
                    }
                }
            }
        });
        return done(json!({"cleared": true}));
    }

    let ctrl_idx = a.u64("controller_track")?;
    let listener_indices = a.ids("listener_tracks")?;
    let p = app.project();
    let ctrl = track_at(p, ctrl_idx)?;
    if ctrl.kind != TrackKind::Audio {
        return Err(tr("controller_track must be an audio track.").into());
    }
    let ctrl_id = ctrl.id;
    let mut listener_ids = Vec::with_capacity(listener_indices.len());
    for li in &listener_indices {
        let lt = track_at(p, *li)?;
        if lt.kind != TrackKind::Audio {
            return Err(format!("Listener track {li} must be an audio track."));
        }
        if lt.id == ctrl_id {
            return Err(tr("A track cannot duck itself.").into());
        }
        listener_ids.push(lt.id);
    }

    app.agent_modify(|proj| {
        if let Some(t) = proj.track_by_id_mut(ctrl_id) {
            t.ducking = Some(Ducking { floor_db, peak });
        }
        for &lid in &listener_ids {
            if let Some(t) = proj.track_by_id_mut(lid) {
                t.duck_listener = true;
            }
        }
    });

    // Synchronously analyze controller audio clips so ducking takes effect immediately.
    let unread: Vec<ClipId> = app
        .project()
        .track(ctrl_id)
        .map(|t| t.clips.iter().map(|c| c.id).collect())
        .unwrap_or_default();
    let mut analyzed = 0usize;
    if !unread.is_empty() {
        app.agent_sync_engine();
        if app.engine.start_ducking_analysis(&unread) {
            let deadline = Instant::now() + Duration::from_secs(60);
            let done_prog = loop {
                if let Some(dp) = app.engine.ducking_progress()
                    && dp.finished
                {
                    break Some(dp);
                }
                if Instant::now() >= deadline {
                    break None;
                }
                std::thread::sleep(Duration::from_millis(10));
            };
            app.engine.cancel_ducking_analysis();
            if let Some(dp) = done_prog
                && !dp.results.is_empty()
            {
                analyzed = dp.results.len();
                app.history.amend(|proj| {
                    for (cid, levels) in &dp.results {
                        if let Some(c) = proj.clip_mut(*cid) {
                            let own = c.duck_levels.as_ref().and_then(|l| l.own);
                            c.duck_levels = Some(DuckLevels {
                                own,
                                ..levels.clone()
                            });
                        }
                    }
                });
            }
        }
    }

    done(json!({
        "controller_track": ctrl_idx,
        "listener_tracks": listener_indices,
        "floor_db": floor_db,
        "peak": peak,
        "analyzed_events": analyzed,
    }))
}

fn video_bus_envelope_kind(name: &str) -> Result<EnvelopeKind, String> {
    match name {
        "motion_blur" => Ok(EnvelopeKind::MotionBlur),
        "supersampling" => Ok(EnvelopeKind::Supersampling),
        "fade_to_color" => Ok(EnvelopeKind::FadeToColor),
        "mute" => Ok(EnvelopeKind::Mute),
        other => Err(trf!(
            "Unknown Video Bus envelope \"{}\": use motion_blur, supersampling, fade_to_color or mute.",
            other
        )),
    }
}

fn set_video_bus(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let motion_blur = a.opt_f64("motion_blur")?;
    let supersampling = a.opt_f64("supersampling")?;
    let fade_to_color = a.opt_f64("fade_to_color")?;
    let mute = a.opt_bool("mute")?;
    let bypass = a.opt_bool("bypass")?;
    let env_kind = a
        .opt_str("envelope")?
        .map(video_bus_envelope_kind)
        .transpose()?;
    let clear_env = a.bool_or("clear_envelope", false)?;

    let mut env_points: Vec<(Tick, f32, Option<KeyCurve>)> = Vec::new();
    if let Some(arr) = a.get("points").and_then(Value::as_array) {
        for (i, pt) in arr.iter().enumerate() {
            let at = pt
                .get("at")
                .and_then(Value::as_f64)
                .filter(|s| *s >= 0.0)
                .ok_or_else(|| format!("points[{i}] needs numeric \"at\" (>= 0)."))?;
            let val = pt
                .get("value")
                .and_then(Value::as_f64)
                .ok_or_else(|| format!("points[{i}] needs numeric \"value\"."))?;
            let curve = pt.get("curve").and_then(Value::as_str).map(key_curve);
            env_points.push((Tick::from_seconds_f64(at), val as f32, curve));
        }
    }

    app.agent_edit(|p| -> Result<(), bv_timeline::EditError> {
        if let Some(mb) = motion_blur {
            p.video_bus.motion_blur = (mb as f32).clamp(0.0, 2.0);
        }
        if let Some(ss) = supersampling {
            p.video_bus.supersampling = (ss as f32).clamp(0.0, 16.0);
        }
        if let Some(m) = mute {
            p.video_bus.muted = m;
        }
        if let Some(b) = bypass {
            p.video_bus.bypass = b;
        }
        if let Some(ftc) = fade_to_color {
            if !p
                .video_bus
                .envelopes
                .iter()
                .any(|e| e.kind == EnvelopeKind::FadeToColor)
            {
                p.toggle_video_bus_envelope(EnvelopeKind::FadeToColor, KeyCurve::Linear)?;
            }
            p.set_envelope_point(
                EnvelopeOwner::VideoBus,
                EnvelopeKind::FadeToColor,
                Tick::ZERO,
                (ftc as f32).clamp(-1.0, 1.0),
            )?;
        }
        if let Some(kind) = env_kind {
            let exists = p.video_bus.envelopes.iter().any(|e| e.kind == kind);
            if exists && clear_env {
                p.toggle_video_bus_envelope(kind, KeyCurve::Linear)?;
            }
            if !env_points.is_empty() {
                if !p.video_bus.envelopes.iter().any(|e| e.kind == kind) {
                    p.toggle_video_bus_envelope(kind, KeyCurve::Linear)?;
                }
                for &(at, val, curve) in &env_points {
                    let i = p.set_envelope_point(EnvelopeOwner::VideoBus, kind, at, val)?;
                    if let Some(c) = curve {
                        p.set_envelope_curve(EnvelopeOwner::VideoBus, kind, i, c)?;
                    }
                }
            }
        }
        Ok(())
    })?;

    let vb = &app.project().video_bus;
    done(json!({
        "muted": vb.muted,
        "bypass": vb.bypass,
        "motion_blur": vb.motion_blur,
        "supersampling": vb.supersampling,
        "envelopes": vb.envelopes.iter().map(|e| json!({
            "kind": format!("{:?}", e.kind).to_lowercase(),
            "points": e.points.iter().map(|pt| json!({
                "at": secs(pt.at),
                "value": pt.value,
                "curve": key_curve_name(pt.curve),
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    }))
}

// =============================================================================
// Tool registry
// =============================================================================

pub(super) fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "probe_media",
            title: "Probe a media file on disk",
            description: "Inspects any video, audio, or image file on disk WITHOUT importing it into the project: returns duration, video width/height/fps, and audio stream count/sample_rate/channels.",
            properties: || json!({"path": arg("string", "Full path to the media file on disk.")}),
            required: &["path"],
            kind: Kind::Read,
            run: probe_media,
        },
        Tool {
            name: "detect_silence",
            title: "Detect silence & speech ranges",
            description: "Analyzes an audio event or imported media item using Regas's silence scanner and returns exact `silence_ranges`, `speech_ranges`, and total durations.",
            properties: || {
                json!({
                    "event": arg("integer", "Audio event id to analyze (in timeline time)."),
                    "media": arg("integer", "Imported media id to analyze (in media time)."),
                    "stream": arg("integer", "Audio stream index when using `media` (default 0)."),
                    "threshold_db": arg("number", "Silence threshold in dBFS, -80 to -5 (default -34.0)."),
                    "min_silence_ms": arg("integer", "Minimum silence duration in ms, 50-10000 (default 450)."),
                    "padding_ms": arg("integer", "Speech padding preserved on each side in ms, 0-1000 (default 80)."),
                })
            },
            required: &[],
            kind: Kind::Read,
            run: detect_silence,
        },
        Tool {
            name: "remove_silence",
            title: "Auto remove silence (Jump Cut)",
            description: "One-call automatic jump-cut silence removal on an audio event or audio track: splits linked video+audio around dead air and ripple-deletes silence in 1 atomic undo step.",
            properties: || {
                json!({
                    "event": arg("integer", "Audio event id (omit to process `track` or first audio event)."),
                    "track": arg("integer", "Audio track index (processes all audio events on track)."),
                    "threshold_db": arg("number", "Silence threshold in dBFS, -80 to -5 (default -34.0)."),
                    "min_silence_ms": arg("integer", "Minimum silence duration in ms, 50-10000 (default 450)."),
                    "padding_ms": arg("integer", "Speech padding in ms, 0-1000 (default 80)."),
                    "ripple": arg("boolean", "Close silent gaps via ripple delete (default true)."),
                    "grouped": arg("boolean", "Cut linked video+audio together (default true)."),
                })
            },
            required: &[],
            kind: Kind::Edit,
            run: remove_silence,
        },
        Tool {
            name: "detect_scenes",
            title: "Detect video scene cuts",
            description: "Analyzes a video media item or video event for shot/scene changes using luminance histogram deltas, returning cut timestamps and optionally adding timeline markers.",
            properties: || {
                json!({
                    "media": arg("integer", "Imported video media id."),
                    "event": arg("integer", "Video event id on the timeline."),
                    "threshold": arg("number", "Histogram change threshold 0.05-0.95 (default 0.30; lower = more sensitive)."),
                    "from": arg("number", "Optional start time in seconds (with `media`)."),
                    "to": arg("number", "Optional end time in seconds (with `media`)."),
                    "add_markers": arg("boolean", "Add timeline markers at each detected cut (default false)."),
                    "offset": arg("number", "Timeline offset in seconds added to cuts/markers (default 0.0)."),
                })
            },
            required: &[],
            kind: Kind::Edit,
            run: detect_scenes,
        },
        Tool {
            name: "measure_loudness",
            title: "Measure EBU R 128 loudness",
            description: "Mixes the project (or `[from, to]`) and measures BS.1770 / EBU R 128 integrated loudness (LUFS), peak level (dBFS/dBTP), loudness range (LRA), momentary max, and short-term max.",
            properties: || {
                json!({
                    "from": arg("number", "Optional range start in seconds."),
                    "to": arg("number", "Optional range end in seconds."),
                })
            },
            required: &[],
            kind: Kind::Read,
            run: measure_loudness,
        },
        Tool {
            name: "normalize_loudness",
            title: "Normalize project loudness (LUFS)",
            description: "Measures EBU R 128 integrated loudness and adjusts the Master Bus gain to hit `target_lufs` (default -14.0 LUFS for YouTube), optionally ensuring a -1.0 dB safety Limiter on Master FX.",
            properties: || {
                json!({
                    "target_lufs": arg("number", "Target integrated loudness in LUFS, -36 to -5 (default -14.0)."),
                    "add_limiter": arg("boolean", "Ensure a -1.0 dB safety Limiter on Master FX (default true)."),
                    "from": arg("number", "Optional measurement start in seconds."),
                    "to": arg("number", "Optional measurement end in seconds."),
                })
            },
            required: &[],
            kind: Kind::Edit,
            run: normalize_loudness,
        },
        Tool {
            name: "analyze_audio_peaks",
            title: "Analyze audio peak/RMS curve",
            description: "Returns a bucketed RMS & peak dB curve (`buckets` 10-500) over `[from, to]` for an imported media item so an AI can pinpoint song drops, loud action hits, and quiet speech.",
            properties: || {
                json!({
                    "media": arg("integer", "Imported media id."),
                    "stream": arg("integer", "Audio stream index (default 0)."),
                    "from": arg("number", "Start time in seconds (default 0.0)."),
                    "to": arg("number", "End time in seconds (default media duration)."),
                    "buckets": arg("integer", "Number of time buckets 10-500 (default 100)."),
                })
            },
            required: &["media"],
            kind: Kind::Read,
            run: analyze_audio_peaks,
        },
        Tool {
            name: "diagnose_project",
            title: "Diagnose project quality & issues",
            description: "Runs a comprehensive QA audit across the project: detects offline/missing media, uncovered black video gaps, micro-sliver clips (< 0.1s), high-FPS clips with resample disabled, overlaps without transitions, and YouTube chapter rule warnings.",
            properties: || json!({}),
            required: &[],
            kind: Kind::Read,
            run: diagnose_project,
        },
        Tool {
            name: "get_pan_crop",
            title: "Read event Pan/Crop",
            description: "Reads a video event's Pan/Crop framing (current values at `at` plus all keyframes) in intuitive normalized units: `zoom` (1.0 = full frame, 2.0 = 2x zoom), `x`/`y` (-1..1 offset), `rotation_deg`, `flip_h`, `flip_v`, `curve`, `smoothness`, and `crop`.",
            properties: || {
                json!({
                    "event": arg("integer", "Video event id."),
                    "at": arg("number", "Timeline timestamp to evaluate at (defaults to event start)."),
                })
            },
            required: &["event"],
            kind: Kind::Read,
            run: get_pan_crop,
        },
        Tool {
            name: "set_pan_crop",
            title: "Set / keyframe event Pan/Crop",
            description: "Sets or keyframes a video event's Pan/Crop using normalized controls (`zoom`, `x`, `y`, `rotation_deg`, `flip_h`, `flip_v`, `crop`, `curve`, `smoothness`, `keep_aspect`, `fill`) OR a batch `keyframes: [{at, zoom, x, y, rotation_deg, curve, smoothness}, ...]` array in 1 atomic undo step.",
            properties: || {
                json!({
                    "event": arg("integer", "Video event id."),
                    "at": arg("number", "Timeline timestamp for a single keyframe (seconds; omit for event start)."),
                    "zoom": arg("number", "Zoom factor (1.0 = full, 2.0 = 2x zoomed in, 0.1-20.0)."),
                    "x": arg("number", "Horizontal pan offset (-1.0 left to +1.0 right; 0.0 center)."),
                    "y": arg("number", "Vertical pan offset (-1.0 top to +1.0 bottom; 0.0 center)."),
                    "rotation_deg": arg("number", "Rotation angle in degrees."),
                    "flip_h": arg("boolean", "Mirror horizontally."),
                    "flip_v": arg("boolean", "Mirror vertically."),
                    "crop": {"type": "array", "description": "Edge crop fractions [left, right, top, bottom] (0.0-1.0).", "items": {"type": "number"}},
                    "curve": choice(&["linear", "fast", "slow", "smooth", "sharp", "hold"], "Interpolation curve."),
                    "smoothness": arg("number", "Path smoothness 0.0-1.0."),
                    "keep_aspect": arg("boolean", "Maintain source aspect ratio."),
                    "fill": arg("boolean", "Stretch box to fill output frame."),
                    "clear_keyframes": arg("boolean", "Clear existing Pan/Crop keyframes first."),
                    "keyframes": {
                        "type": "array",
                        "description": "Batch keyframes: [{\"at\": sec (or \"local\": sec), \"zoom\": 1.2, \"x\": 0, \"y\": 0, \"rotation_deg\": 0, \"curve\": \"smooth\", \"smoothness\": 0.5}, ...].",
                        "items": {"type": "object"}
                    },
                })
            },
            required: &["event"],
            kind: Kind::Edit,
            run: set_pan_crop,
        },
        Tool {
            name: "get_track_motion",
            title: "Read 2D/3D Track Motion",
            description: "Reads a video track's 2D & 3D Track Motion (position, scale, rotation, orientation, 2D shadow, 2D glow, and keyframes) at `at`.",
            properties: || {
                json!({
                    "track": arg("integer", "Video track index (0 = top)."),
                    "at": arg("number", "Timeline timestamp in seconds (default cursor)."),
                    "parent": arg("boolean", "Read Parent Motion instead of Track Motion (default false)."),
                })
            },
            required: &["track"],
            kind: Kind::Read,
            run: get_track_motion,
        },
        Tool {
            name: "set_track_motion",
            title: "Set / keyframe 2D & 3D Track Motion",
            description: "Sets or keyframes a video track's 2D or 3D Track Motion (`x`, `y`, `z`, `scale_x`, `scale_y`, `rot_x`, `rot_y`, `rot_z`, `shadow`, `glow`) or batch `keyframes`. Automatically switches track to `3d_source_alpha` if 3D parameters (`z`, `rot_x`, `rot_y`) are provided.",
            properties: || {
                json!({
                    "track": arg("integer", "Video track index (0 = top)."),
                    "at": arg("number", "Timeline timestamp in seconds (default 0.0)."),
                    "parent": arg("boolean", "Edit Parent Motion instead of Track Motion (default false)."),
                    "x": arg("number", "Horizontal offset in frame widths (0 = center)."),
                    "y": arg("number", "Vertical offset in frame heights (0 = center, +y = up)."),
                    "z": arg("number", "3D depth in frame widths (positive = away from camera)."),
                    "scale_x": arg("number", "Width fraction of frame (1.0 = full width)."),
                    "scale_y": arg("number", "Height fraction of frame (1.0 = full height)."),
                    "rot_x": arg("number", "3D pitch rotation in degrees."),
                    "rot_y": arg("number", "3D yaw rotation in degrees."),
                    "rot_z": arg("number", "Roll / 2D rotation in degrees."),
                    "orient_x": arg("number", "3D X orientation in degrees."),
                    "orient_y": arg("number", "3D Y orientation in degrees."),
                    "orient_z": arg("number", "3D Z orientation in degrees."),
                    "curve": choice(&["linear", "fast", "slow", "smooth", "sharp", "hold"], "Keyframe curve."),
                    "smoothness": arg("number", "2D path smoothness 0-100."),
                    "shadow": {"type": ["boolean", "object"], "description": "2D shadow: bool or {enabled, x, y, size, blur, intensity, color}."},
                    "glow": {"type": ["boolean", "object"], "description": "2D glow: bool or {enabled, x, y, size, blur, intensity, color}."},
                    "clear": arg("boolean", "Reset Track Motion to identity before applying."),
                    "keyframes": {
                        "type": "array",
                        "description": "Batch keyframes: [{\"at\": sec, \"x\": 0, \"y\": 0, \"z\": 0, \"scale_x\": 0.8, \"scale_y\": 0.8, \"rot_y\": 15, \"curve\": \"smooth\"}, ...].",
                        "items": {"type": "object"}
                    },
                })
            },
            required: &["track"],
            kind: Kind::Edit,
            run: set_track_motion,
        },
        Tool {
            name: "insert_transition_between",
            title: "Insert transition between two events",
            description: "Cleanly overlaps `event_b` onto `event_a` by `length` seconds (optionally rippling later events on that track) and applies an entrance transition effect (`org.regas.fx.WhipPan`, `org.regas.fx.TileWhip`, `org.regas.fx.ZoomPunch`, `org.regas.fx.CrossDissolve`, etc.) in 1 atomic undo step.",
            properties: || {
                json!({
                    "event_a": arg("integer", "Earlier video event id."),
                    "event_b": arg("integer", "Later video event id (on the same track)."),
                    "effect": arg("string", "Transition OFX id (omit for plain crossfade overlap)."),
                    "length": arg("number", "Overlap/transition length in seconds (default 0.30)."),
                    "ripple": arg("boolean", "Also shift events after event_b by the same delta (default true)."),
                })
            },
            required: &["event_a", "event_b"],
            kind: Kind::Edit,
            run: insert_transition_between,
        },
        Tool {
            name: "copy_effects",
            title: "Copy effects between events",
            description: "Copies the FX chain (and optionally Pan/Crop framing) from `from_event` to one or more `to_events` in 1 atomic undo step.",
            properties: || {
                json!({
                    "from_event": arg("integer", "Source event id."),
                    "to_events": {"type": "array", "description": "Target event ids.", "items": {"type": "integer"}},
                    "include_pan_crop": arg("boolean", "Also copy Pan/Crop keyframes (video only, default false)."),
                    "replace": arg("boolean", "Replace target effects instead of appending (default false)."),
                })
            },
            required: &["from_event", "to_events"],
            kind: Kind::Edit,
            run: copy_effects,
        },
        Tool {
            name: "duplicate_event",
            title: "Duplicate an event",
            description: "Clones an event (including all its effects, Pan/Crop, fades, envelopes, and settings) onto timeline timestamp `at` and optional `track`. Pass `clone_media: true` for generators so the duplicate has independent parameters.",
            properties: || {
                json!({
                    "event": arg("integer", "Source event id."),
                    "at": arg("number", "Destination start time in seconds."),
                    "track": arg("integer", "Optional destination track index (defaults to same track)."),
                    "clone_media": arg("boolean", "Clone underlying media so generator edits stay independent (default false)."),
                })
            },
            required: &["event", "at"],
            kind: Kind::Edit,
            run: duplicate_event,
        },
        Tool {
            name: "close_gaps",
            title: "Close gaps on a track",
            description: "Removes all empty gaps between clips on a track (optionally within `[from, to]`) in 1 atomic undo step.",
            properties: || {
                json!({
                    "track": arg("integer", "Track index (0 = top)."),
                    "from": arg("number", "Optional range start in seconds."),
                    "to": arg("number", "Optional range end in seconds."),
                })
            },
            required: &["track"],
            kind: Kind::Edit,
            run: close_gaps,
        },
        Tool {
            name: "list_effect_presets",
            title: "List built-in FX presets",
            description: "Lists all factory presets built into a Regas effect, transition, or generator (e.g. `org.regas.ColorCorrector`, `org.regas.fx.SuperGlow`).",
            properties: || json!({"effect": arg("string", "Effect/generator/transition id.")}),
            required: &["effect"],
            kind: Kind::Read,
            run: list_effect_presets,
        },
        Tool {
            name: "apply_effect_preset",
            title: "Apply a built-in FX preset",
            description: "Applies a named built-in factory preset directly to an effect in a chain (or a generator event with `generated: true`).",
            properties: || {
                let mut m = target_args(true);
                m.insert("preset".into(), arg("string", "Preset name from list_effect_presets."));
                m.insert(
                    "generated".into(),
                    arg("boolean", "With `event`: apply to the event's generator instead of an FX chain slot (index not required)."),
                );
                Value::Object(m)
            },
            required: &["preset"],
            kind: Kind::Edit,
            run: apply_effect_preset,
        },
        Tool {
            name: "list_fonts",
            title: "List installed system fonts",
            description: "Enumerates font families installed on this computer that `org.regas.TitlesText` can render (with optional case-insensitive `search` filter).",
            properties: || json!({"search": arg("string", "Optional substring filter (e.g. \"bold\", \"mono\", \"impact\").")}),
            required: &[],
            kind: Kind::Read,
            run: list_fonts,
        },
        Tool {
            name: "import_subtitles",
            title: "Import SRT/VTT/CSV subtitles",
            description: "Parses an `.srt`, `.vtt`, or `.csv` file (or inline `text`) into styled `org.regas.TitlesText` events on a dedicated top `Subtitles` video track in 1 atomic undo step.",
            properties: || {
                json!({
                    "path": arg("string", "Full path to an .srt, .vtt, or .csv subtitle file."),
                    "text": arg("string", "Inline SRT, VTT, or CSV subtitle content."),
                    "format": choice(&["auto", "srt", "vtt", "csv"], "Subtitle format (default auto)."),
                    "track_name": arg("string", "Target video track name (default \"Subtitles\")."),
                    "font": arg("string", "Font family (default \"Segoe UI\"; check list_fonts)."),
                    "size": arg("number", "Font size in Regas title points (default 28)."),
                    "color": {"type": ["string", "array"], "description": "Text color \"#rrggbb\" or [r,g,b(,a)] (default \"#ffffff\")."},
                    "outline_color": {"type": ["string", "array"], "description": "Outline color (default \"#000000\")."},
                    "outline_width": arg("number", "Outline width 0-20 (default 4.0)."),
                    "shadow": arg("boolean", "Enable drop shadow (default true)."),
                    "y": arg("number", "Vertical position 0.05 (bottom) to 0.95 (top) (default 0.14)."),
                    "animation": choice(&["none", "fade", "pop"], "Subtitle entrance animation (default none)."),
                    "offset": arg("number", "Timeline offset in seconds added to every cue (default 0.0)."),
                })
            },
            required: &[],
            kind: Kind::Edit,
            run: import_subtitles,
        },
        Tool {
            name: "export_subtitles",
            title: "Export subtitles to SRT",
            description: "Exports timeline `Titles & Text` events (or project markers/regions with `from_markers: true`) as SubRip (`.srt`) text, optionally writing to `path`.",
            properties: || {
                json!({
                    "track": arg("integer", "Optional video track index (defaults to Subtitles/Lyrics or all text tracks)."),
                    "from_markers": arg("boolean", "Export project markers/regions instead of text events (default false)."),
                    "path": arg("string", "Optional file path to save the .srt file."),
                    "overwrite": arg("boolean", "Overwrite existing file at `path` (default false)."),
                })
            },
            required: &[],
            kind: Kind::Write,
            run: export_subtitles,
        },
        Tool {
            name: "youtube_chapters",
            title: "Generate YouTube chapters",
            description: "Builds YouTube-ready chapter timestamps from project markers/regions with full YouTube compliance validation (0:00 start, >= 3 chapters, >= 10s spacing).",
            properties: || {
                json!({
                    "include_regions": arg("boolean", "Include project regions as chapters (default true)."),
                    "auto_zero_intro": arg("boolean", "Automatically prepend a 0:00 intro chapter if missing (default true)."),
                    "intro_label": arg("string", "Label for the auto-added 0:00 chapter (default \"Intro\")."),
                })
            },
            required: &[],
            kind: Kind::Read,
            run: youtube_chapters,
        },
        Tool {
            name: "apply_voice_polish",
            title: "Apply YouTube Voice Polish FX",
            description: "Appends Regas's 4-stage creator vocal chain (80Hz High-Pass -> Vocal Compressor -> 3-Band Presence EQ -> -1.0 dB Limiter) to an audio track or audio event in 1 call.",
            properties: || {
                json!({
                    "track": arg("integer", "Audio track index (defaults to first audio track)."),
                    "event": arg("integer", "Optional audio event id instead of a track."),
                })
            },
            required: &[],
            kind: Kind::Edit,
            run: apply_voice_polish,
        },
        Tool {
            name: "switch_aspect_preset",
            title: "Switch creator aspect ratio preset",
            description: "1-click switch of project resolution and 60fps rate to YouTube 1080p60 (1920x1080), 4k60 (3840x2160), Shorts/Reels/TikTok 9:16 (1080x1920), or Square 1:1 (1080x1080).",
            properties: || {
                json!({
                    "preset": choice(&["1080p60", "4k60", "shorts_9_16", "square_1_1"], "Target creator aspect preset."),
                })
            },
            required: &["preset"],
            kind: Kind::Edit,
            run: switch_aspect_preset,
        },
        Tool {
            name: "beat_sync_clips",
            title: "Beat-sync video clips to markers",
            description: "Aligns video clips on a track (or explicit `events[]`) onto project markers (`beats_per_cut`, `crossfade`, optional `add_shake` GPU impact decay) in 1 atomic undo step.",
            properties: || {
                json!({
                    "track": arg("integer", "Video track index (defaults to top non-lyric video track)."),
                    "events": {"type": "array", "description": "Explicit video event ids to sync.", "items": {"type": "integer"}},
                    "beats_per_cut": arg("integer", "Number of beat markers per clip cut, 1-16 (default 2)."),
                    "crossfade": arg("number", "Overlap crossfade duration in seconds, 0.0-1.0 (default 0.08)."),
                    "from_cursor": arg("boolean", "Only use markers at or after the edit cursor (default false)."),
                    "add_shake": arg("boolean", "Add keyframed GPU CameraShake beat impact on each cut (default false)."),
                    "shake_strength": arg("number", "Beat shake intensity 1.0-16.0 (default 5.5)."),
                })
            },
            required: &[],
            kind: Kind::Edit,
            run: beat_sync_clips,
        },
        Tool {
            name: "configure_ducking",
            title: "Configure Auto Ducking",
            description: "Configures VEGAS-style Auto Ducking: makes `controller_track` (e.g. narration) automatically lower `listener_tracks` (e.g. music) by `floor_db` (default -12 dB) + `peak` reduction, and immediately analyzes controller audio.",
            properties: || {
                json!({
                    "controller_track": arg("integer", "Audio track index whose sound triggers ducking."),
                    "listener_tracks": {"type": "array", "description": "Audio track indices whose volume ducks under the controller.", "items": {"type": "integer"}},
                    "floor_db": arg("number", "Floor reduction in dB, -60 to 0 (default -12.0)."),
                    "peak": arg("number", "Additional peak reduction 0.0-1.0 (default 0.0)."),
                    "clear": arg("boolean", "Clear ducking from specified tracks (or all tracks if omitted)."),
                })
            },
            required: &[],
            kind: Kind::Edit,
            run: configure_ducking,
        },
        Tool {
            name: "set_video_bus",
            title: "Configure Video Bus & motion blur",
            description: "Configures the Video Bus track: constant `motion_blur` span (0-2s), `supersampling` (0-16), `fade_to_color` (-1..1), `mute`, `bypass`, and keyframed Video Bus envelopes.",
            properties: || {
                json!({
                    "motion_blur": arg("number", "Motion blur shutter span in seconds (0.0-2.0)."),
                    "supersampling": arg("number", "Video supersampling sub-frames (0.0-16.0)."),
                    "fade_to_color": arg("number", "Constant Fade to Color value (-1.0 to +1.0)."),
                    "mute": arg("boolean", "Mute all video output."),
                    "bypass": arg("boolean", "Bypass Video Output FX and Video Bus envelopes."),
                    "envelope": choice(&["motion_blur", "supersampling", "fade_to_color", "mute"], "Video Bus envelope to edit."),
                    "points": {
                        "type": "array",
                        "description": "Envelope points: [{\"at\": sec, \"value\": number, \"curve\": \"linear\"}, ...].",
                        "items": {"type": "object"}
                    },
                    "clear_envelope": arg("boolean", "Clear existing points on `envelope` before setting `points`."),
                })
            },
            required: &[],
            kind: Kind::Edit,
            run: set_video_bus,
        },
    ]
}
