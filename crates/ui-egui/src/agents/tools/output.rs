//! What comes out of the project: a frame as a picture (for the agent to
//! see, or written to a file), the render templates, renders.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bv_core::{Tick, TimeRange};
use bv_engine::{Availability, Engine, RenderSettings};
use serde_json::{Value, json};

use super::{Args, Kind, Tool, arg, fps, media_of, secs};
use crate::agents::{Outcome, Output};
use crate::app::BananaApp;
use crate::i18n::tr;
use crate::render::templates::Template;

fn done(v: Value) -> Outcome {
    Ok(Output::value(v))
}

/// `rgba` (`w` × `h`) made `width` wide, each pixel the average of those
/// it covers (never wider than it is).
fn shrink(w: u32, h: u32, rgba: &[u8], width: u32) -> (u32, u32, Vec<u8>) {
    if width >= w || w == 0 || h == 0 {
        return (w, h, rgba.to_vec());
    }
    let nw = width.max(1);
    let nh = ((u64::from(h) * u64::from(nw)).div_ceil(u64::from(w)) as u32).max(1);
    let mut out = vec![0u8; (nw * nh * 4) as usize];
    for y in 0..nh {
        let (y0, y1) = (y * h / nh, ((y + 1) * h).div_ceil(nh).min(h));
        for x in 0..nw {
            let (x0, x1) = (x * w / nw, ((x + 1) * w).div_ceil(nw).min(w));
            let mut sum = [0u32; 4];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let i = ((sy * w + sx) * 4) as usize;
                    for k in 0..4 {
                        sum[k] += u32::from(rgba[i + k]);
                    }
                }
            }
            let n = ((y1 - y0) * (x1 - x0)).max(1);
            let o = ((y * nw + x) * 4) as usize;
            for k in 0..4 {
                out[o + k] = ((sum[k] + n / 2) / n) as u8;
            }
        }
    }
    (nw, nh, out)
}

/// The frame at `at`, drawn as a render draws it, over black.
fn frame(app: &mut BananaApp, at: Tick, width: Option<u32>) -> Result<(u32, u32, Vec<u8>), String> {
    app.agent_sync_engine();
    let (w, h, rgba) = app
        .engine
        .snapshot(at, [0.0, 0.0, 0.0, 1.0])
        .ok_or_else(|| tr("The frame could not be drawn.").to_string())?;
    Ok(match width {
        Some(nw) => shrink(w, h, &rgba, nw),
        None => (w, h, rgba),
    })
}

fn preview_frame(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let at = a.opt_time("at")?.unwrap_or(app.cursor);
    let width = a
        .opt_u64("width")?
        .map_or(640, |w| w.clamp(16, 7680) as u32);
    let (w, h, rgba) = frame(app, at, Some(width))?;
    let png = bv_png::encode_rgba8(w, h, &rgba, 6);
    Ok(Output {
        value: json!({"at": secs(at), "width": w, "height": h}),
        image: Some(png),
    })
}

/// Decodes a PNG from `Engine::media_snapshot_png` to RGBA8 `(w, h, bytes)`.
fn decode_media_frame(
    info: &bv_timeline::MediaInfo,
    at: Tick,
    width: u32,
) -> Result<(u32, u32, Vec<u8>), String> {
    if info.video.is_none() {
        return Err(tr("That media has no video stream.").into());
    }
    let png = Engine::media_snapshot_png(info, at)
        .ok_or_else(|| tr("Could not decode a frame from that media.").to_string())?;
    let img = bv_png::decode(&png).map_err(|e| format!("Could not decode frame PNG: {e}"))?;
    let rgba = match img.pixels {
        bv_png::Pixels::Rgba8(v) => v,
        bv_png::Pixels::Rgba16(v) => v.into_iter().map(|c| (c >> 8) as u8).collect(),
    };
    Ok(shrink(img.width, img.height, &rgba, width))
}

fn preview_media_frame(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let media_id = a.u64("media")?;
    let info = media_of(app.project(), media_id)?.clone();
    let at = a.opt_time("at")?.unwrap_or(Tick::ZERO);
    let width = a
        .opt_u64("width")?
        .map_or(640, |w| w.clamp(16, 7680) as u32);
    let (w, h, rgba) = decode_media_frame(&info, at, width)?;
    let png = bv_png::encode_rgba8(w, h, &rgba, 6);
    Ok(Output {
        value: json!({"media": media_id, "at": secs(at), "width": w, "height": h}),
        image: Some(png),
    })
}

/// Clean 5×7 bitmap glyph bitmasks (each row is the low 5 bits, MSB on the left).
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b01110, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110],
        ':' => [0b00000, 0b00100, 0b00100, 0b00000, 0b00100, 0b00100, 0b00000],
        '.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100],
        '-' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        's' => [0b00000, 0b00000, 0b01111, 0b10000, 0b01110, 0b00001, 0b11110],
        _ => [0; 7],
    }
}

/// Formats seconds compactly for a contact-sheet tile label (`0:05.2`, `1:12.0`).
fn format_strip_time(seconds: f64) -> String {
    let s = seconds.max(0.0);
    let mins = (s / 60.0).floor() as u64;
    let rem = s - (mins as f64) * 60.0;
    if mins > 0 {
        format!("{mins}:{rem:04.1}")
    } else {
        format!("{rem:.1}s")
    }
}

/// Burns a crisp dark badge + white 5×7 text label into the top-left of an RGBA8 buffer.
fn draw_label_badge(
    buf: &mut [u8],
    img_w: u32,
    img_h: u32,
    origin_x: u32,
    origin_y: u32,
    text: &str,
) {
    let scale: u32 = 2;
    let char_w = 5 * scale;
    let char_h = 7 * scale;
    let gap = scale;
    let pad_x = 5;
    let pad_y = 4;
    let text_w = (text.chars().count() as u32) * (char_w + gap);
    let box_w = text_w.saturating_sub(gap) + pad_x * 2;
    let box_h = char_h + pad_y * 2;
    let x0 = origin_x + 4;
    let y0 = origin_y + 4;
    // Translucent dark backdrop (75% black).
    for dy in 0..box_h {
        let py = y0 + dy;
        if py >= img_h {
            break;
        }
        for dx in 0..box_w {
            let px = x0 + dx;
            if px >= img_w {
                break;
            }
            let idx = ((py * img_w + px) * 4) as usize;
            buf[idx] = (u16::from(buf[idx]) / 4) as u8;
            buf[idx + 1] = (u16::from(buf[idx + 1]) / 4) as u8;
            buf[idx + 2] = (u16::from(buf[idx + 2]) / 4) as u8;
            buf[idx + 3] = 255;
        }
    }
    // Crisp white glyph pixels.
    for (ci, ch) in text.chars().enumerate() {
        let rows = glyph_5x7(ch);
        let gx = x0 + pad_x + (ci as u32) * (char_w + gap);
        let gy = y0 + pad_y;
        for (ry, &mask) in rows.iter().enumerate() {
            for rx in 0..5u32 {
                if (mask >> (4 - rx)) & 1 == 0 {
                    continue;
                }
                for sy in 0..scale {
                    let py = gy + (ry as u32) * scale + sy;
                    if py >= img_h {
                        continue;
                    }
                    for sx in 0..scale {
                        let px = gx + rx * scale + sx;
                        if px >= img_w {
                            continue;
                        }
                        let idx = ((py * img_w + px) * 4) as usize;
                        buf[idx] = 255;
                        buf[idx + 1] = 255;
                        buf[idx + 2] = 255;
                        buf[idx + 3] = 255;
                    }
                }
            }
        }
    }
}

fn preview_strip(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let media_id = a.opt_u64("media")?;
    let media_info = match media_id {
        Some(id) => Some(media_of(app.project(), id)?.clone()),
        None => None,
    };
    let count = a.opt_u64("count")?.unwrap_or(9).clamp(2, 16) as usize;
    let cols = a.opt_u64("cols")?.unwrap_or(3).clamp(1, 4) as usize;
    let thumb_width = a.opt_u64("thumb_width")?.unwrap_or(320).clamp(160, 480) as u32;

    let total_dur = match &media_info {
        Some(m) => m.duration,
        None => app.project().duration(),
    };
    let from = a.opt_time("from")?.unwrap_or(Tick::ZERO);
    let to = a.opt_time("to")?.unwrap_or(total_dur);
    if to < from {
        return Err(tr("\"to\" must be greater than or equal to \"from\".").into());
    }
    let span = (to - from).as_seconds_f64();
    let mut timestamps = Vec::with_capacity(count);
    for i in 0..count {
        let u = i as f64 / (count - 1).max(1) as f64;
        let mut s = from.as_seconds_f64() + span * u;
        // Avoid sampling exactly past the last frame on the final tile.
        if i + 1 == count && span > 0.05 && to >= total_dur && total_dur > Tick::ZERO {
            s = (s - 0.02).max(from.as_seconds_f64());
        }
        timestamps.push(Tick::from_seconds_f64(s));
    }

    let mut tiles: Vec<(u32, u32, Vec<u8>)> = Vec::with_capacity(count);
    for &t in &timestamps {
        let tile = match &media_info {
            Some(info) => decode_media_frame(info, t, thumb_width)?,
            None => frame(app, t, Some(thumb_width))?,
        };
        tiles.push(tile);
    }
    let (cell_w, cell_h) = (tiles[0].0, tiles[0].1);
    let rows = count.div_ceil(cols);
    let gap: u32 = 2;
    let grid_w = (cols as u32) * cell_w + (cols.saturating_sub(1) as u32) * gap;
    let grid_h = (rows as u32) * cell_h + (rows.saturating_sub(1) as u32) * gap;
    let mut grid = vec![16u8; (grid_w * grid_h * 4) as usize];
    for px in grid.chunks_exact_mut(4) {
        px[3] = 255;
    }

    for (idx, (tw, th, rgba)) in tiles.iter().enumerate() {
        let col = (idx % cols) as u32;
        let row = (idx / cols) as u32;
        let ox = col * (cell_w + gap);
        let oy = row * (cell_h + gap);
        let copy_w = (*tw).min(cell_w);
        let copy_h = (*th).min(cell_h);
        for y in 0..copy_h {
            let src_off = (y * tw * 4) as usize;
            let dst_off = (((oy + y) * grid_w + ox) * 4) as usize;
            let row_bytes = (copy_w * 4) as usize;
            grid[dst_off..dst_off + row_bytes].copy_from_slice(&rgba[src_off..src_off + row_bytes]);
        }
        let label = format_strip_time(timestamps[idx].as_seconds_f64());
        draw_label_badge(&mut grid, grid_w, grid_h, ox, oy, &label);
    }

    let png = bv_png::encode_rgba8(grid_w, grid_h, &grid, 6);
    Ok(Output {
        value: json!({
            "media": media_id,
            "count": count,
            "cols": cols,
            "rows": rows,
            "width": grid_w,
            "height": grid_h,
            "tile_width": cell_w,
            "tile_height": cell_h,
            "timestamps": timestamps.iter().map(|&t| secs(t)).collect::<Vec<_>>(),
        }),
        image: Some(png),
    })
}

/// A file about to be written: its folder there, and itself not, unless
/// `overwrite`.
fn writable(path: &Path, overwrite: bool) -> Result<(), String> {
    if path.is_dir() {
        return Err(trf!("{} is a folder.", path.display()));
    }
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty())
        && !dir.is_dir()
    {
        return Err(trf!("There is no folder {}.", dir.display()));
    }
    if path.exists() && !overwrite {
        return Err(trf!(
            "{} exists: give \"overwrite\": true to write over it.",
            path.display()
        ));
    }
    Ok(())
}

fn export_frame(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let path = PathBuf::from(a.str("path")?);
    writable(&path, a.bool_or("overwrite", false)?)?;
    let at = a.opt_time("at")?.unwrap_or(app.cursor);
    let width = a.opt_u64("width")?.map(|w| w.clamp(16, 7680) as u32);
    let (w, h, rgba) = frame(app, at, width)?;
    let png = bv_png::encode_rgba8(w, h, &rgba, 6);
    crate::safe_file::save(&path, &png).map_err(|e| trf!("Could not save: {}", e))?;
    done(json!({"path": path.to_string_lossy(), "at": secs(at), "width": w, "height": h}))
}

fn template_json(t: &Template, app: &BananaApp) -> Value {
    let s = &app.project().settings;
    json!({
        "id": t.id,
        "name": t.name(),
        "format": t.format.name(),
        "extension": t.format.extension(),
        "ready": t.availability() == Availability::Ready,
        "custom": t.custom_name.is_some(),
        "video": t.video_for(s).map(|v| json!({"width": v.width, "height": v.height, "frame_rate": fps(v.frame_rate)})),
        "audio": t.audio_for(s).map(|a| json!({"sample_rate": a.sample_rate, "channels": a.channels})),
    })
}

fn list_render_templates(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let search = a.opt_str("search")?.map(str::to_lowercase);
    let ready_only = a.bool_or("ready_only", true)?;
    let list: Vec<Value> = crate::render::all_templates(app)
        .iter()
        .filter(|t| !ready_only || t.availability() == Availability::Ready)
        .filter(|t| {
            search.as_ref().is_none_or(|q| {
                t.id.to_lowercase().contains(q)
                    || t.name().to_lowercase().contains(q)
                    || t.format.name().to_lowercase().contains(q)
            })
        })
        .map(|t| template_json(t, app))
        .collect();
    done(json!({"templates": list}))
}

/// The template `wanted` names (its id or its name), else the best for a
/// file of `ext`: ready, its picture the project's size and rate.
fn pick_template(app: &BananaApp, wanted: Option<&str>, ext: &str) -> Result<Template, String> {
    let all = crate::render::all_templates(app);
    if let Some(w) = wanted {
        let t = all
            .iter()
            .find(|t| t.id == w)
            .or_else(|| all.iter().find(|t| t.name().eq_ignore_ascii_case(w)))
            .ok_or_else(|| {
                trf!(
                    "There is no render template {} (list_render_templates gives them).",
                    w
                )
            })?;
        if t.availability() != Availability::Ready {
            return Err(trf!(
                "The template {} cannot render on this computer (no encoder for it).",
                w
            ));
        }
        return Ok(t.clone());
    }
    let s = &app.project().settings;
    let (w, h) = s.output_size();
    let fits: Vec<&Template> = all
        .iter()
        .filter(|t| {
            t.availability() == Availability::Ready
                && t.format.extension().eq_ignore_ascii_case(ext)
        })
        .collect();
    fits.iter()
        .find(|t| t.video_for(s).is_some_and(|v| (v.width, v.height) == (w, h) && v.frame_rate == s.frame_rate))
        .or_else(|| fits.first())
        .map(|t| (*t).clone())
        .ok_or_else(|| trf!("No render template makes .{} files here: give \"template\" (list_render_templates gives them).", ext))
}

fn render(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    if app.agent_render_running() {
        return Err(tr(
            "A render is going on: wait for it (render_status) or cancel it (cancel_render).",
        )
        .into());
    }
    let mut path = PathBuf::from(a.str("path")?);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let t = pick_template(app, a.opt_str("template")?, &ext)?;
    if !t.format.extension().eq_ignore_ascii_case(&ext) {
        path.set_extension(t.format.extension());
    }
    writable(&path, a.bool_or("overwrite", false)?)?;
    let p = app.project();
    let from = a.opt_time("from")?.unwrap_or(Tick::ZERO);
    let to = a.opt_time("to")?.unwrap_or_else(|| p.duration());
    if to <= from {
        return Err(
            tr("There is nothing to render there: the end must come after the start.").into(),
        );
    }
    let s = RenderSettings {
        format: t.format,
        path: path.clone(),
        range: TimeRange::from_bounds(from, to),
        video: t.video_for(&p.settings),
        audio: t.audio_for(&p.settings),
        options: bv_engine::RenderOptions {
            no_recompress: app.settings.prefs.no_recompress,
            ..app.settings.render.options
        },
        project_file: app.project_path.clone(),
    };
    let job = app.agent_start_render(s);
    done(json!({
        "job": job,
        "path": path.to_string_lossy(),
        "template": t.id,
        "from": secs(from),
        "to": secs(to),
    }))
}

fn render_status(app: &mut BananaApp, _: &Args<'_>) -> Outcome {
    let Some((job, path, p)) = app.agent_render_status() else {
        return Err(tr("No render was started.").into());
    };
    let state = match &p {
        None => "starting",
        Some(p) if !p.finished => "running",
        Some(p) if p.cancelled => "cancelled",
        Some(p) if p.error.is_some() => "failed",
        Some(_) => "done",
    };
    done(json!({
        "job": job,
        "path": path.to_string_lossy(),
        "state": state,
        "progress": p.as_ref().map_or(0.0, |p| f64::from(p.fraction())),
        "elapsed": p.as_ref().map(|p| (p.elapsed_secs * 10.0).round() / 10.0),
        "error": p.as_ref().and_then(|p| p.error.clone()),
        "files": p.as_ref().map(|p| p.files.iter().map(|f| f.to_string_lossy().into_owned()).collect::<Vec<_>>()),
    }))
}

fn render_wait(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let timeout_sec = a.opt_u64("timeout_sec")?.unwrap_or(300).clamp(5, 3600);
    let started = render(app, a)?;
    if !app.agents.headless {
        let mut val = started.value;
        val["state"] = json!("running");
        val["note"] = json!(
            "Live window mode: render started asynchronously so the UI stays responsive; poll render_status until state == done."
        );
        return done(val);
    }
    let path = started.value["path"].as_str().unwrap_or_default().to_string();
    let template = started.value["template"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let deadline = Instant::now() + Duration::from_secs(timeout_sec);
    loop {
        if let Some((job, p_path, Some(prog))) = app.agent_render_status()
            && prog.finished
        {
            let state = if prog.cancelled {
                "cancelled"
            } else if prog.error.is_some() {
                "failed"
            } else {
                "done"
            };
            let file_size = std::fs::metadata(&p_path).map(|m| m.len()).ok();
            return done(json!({
                "job": job,
                "path": p_path.to_string_lossy(),
                "template": template,
                "state": state,
                "progress": f64::from(prog.fraction()),
                "elapsed": (prog.elapsed_secs * 10.0).round() / 10.0,
                "file_size_bytes": file_size,
                "error": prog.error,
                "files": prog.files.iter().map(|f| f.to_string_lossy().into_owned()).collect::<Vec<_>>(),
            }));
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "Render to {path} did not finish within {timeout_sec}s; check render_status or call cancel_render."
            ));
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn cancel_render(app: &mut BananaApp, _: &Args<'_>) -> Outcome {
    if !app.agent_render_running() {
        return Err(tr("No render is going on.").into());
    }
    app.engine.cancel_render();
    done(json!({"cancelled": true}))
}

pub(super) fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "preview_frame",
            title: "See a frame",
            description: "The project's frame at a time (the cursor if not given) as a picture, drawn as a render draws it (every effect, full quality), made `width` pixels wide (640 if not given).",
            properties: || {
                json!({
                    "at": arg("number", "The time (seconds)."),
                    "width": arg("integer", "The picture's width in pixels (640 if not given)."),
                })
            },
            required: &[],
            kind: Kind::Read,
            run: preview_frame,
        },
        Tool {
            name: "preview_media_frame",
            title: "Preview a raw media frame",
            description: "Renders a single frame from an imported media item at media time `at` (default 0.0) without placing it on the timeline.",
            properties: || {
                json!({
                    "media": arg("integer", "The media's id."),
                    "at": arg("number", "Media timestamp in seconds (default 0.0)."),
                    "width": arg("integer", "Output width in pixels (default 640)."),
                })
            },
            required: &["media"],
            kind: Kind::Read,
            run: preview_media_frame,
        },
        Tool {
            name: "preview_strip",
            title: "Contact-sheet preview strip",
            description: "Renders `count` (2-16, default 9) evenly spaced frames across `[from, to]` of the timeline — or of an imported raw `media` item — into ONE labeled contact-sheet PNG grid with timestamps burned onto each tile. Ideal for visually scanning a whole clip or edit in 1 call!",
            properties: || {
                json!({
                    "from": arg("number", "Start time in seconds (default 0.0)."),
                    "to": arg("number", "End time in seconds (default project or media duration)."),
                    "count": arg("integer", "Number of tiles 2-16 (default 9)."),
                    "cols": arg("integer", "Grid columns 1-4 (default 3)."),
                    "thumb_width": arg("integer", "Each tile's width in pixels 160-480 (default 320)."),
                    "media": arg("integer", "Optional imported media id to inspect raw media without placing on timeline."),
                })
            },
            required: &[],
            kind: Kind::Read,
            run: preview_strip,
        },
        Tool {
            name: "export_frame",
            title: "Save a frame as a picture",
            description: "Writes the project's frame at a time as a PNG file (the project's output size, or `width` pixels wide).",
            properties: || {
                json!({
                    "path": arg("string", "The PNG file (a full path)."),
                    "at": arg("number", "The time (seconds)."),
                    "width": arg("integer", "The picture's width in pixels."),
                    "overwrite": arg("boolean", "Write over a file that is there."),
                })
            },
            required: &["path"],
            kind: Kind::Write,
            run: export_frame,
        },
        Tool {
            name: "list_render_templates",
            title: "List render templates",
            description: "The render templates (Regas's and the user's): id, name, file format and extension, picture size and frame rate, sound, whether this computer can render them.",
            properties: || {
                json!({
                    "search": arg("string", "Only those whose id, name or format has this text."),
                    "ready_only": arg("boolean", "Only those this computer can render (default true)."),
                })
            },
            required: &[],
            kind: Kind::Read,
            run: list_render_templates,
        },
        Tool {
            name: "render",
            title: "Render",
            description: "Starts rendering the project (or from `from` to `to`) to a file with a template (its id or name; without one, the best for the file's extension at the project's size and rate). Returns at once: render_status follows it.",
            properties: || {
                json!({
                    "path": arg("string", "The file (a full path)."),
                    "template": arg("string", "The template's id or name."),
                    "from": arg("number", "Where to start (seconds)."),
                    "to": arg("number", "Where to end (seconds)."),
                    "overwrite": arg("boolean", "Write over a file that is there."),
                })
            },
            required: &["path"],
            kind: Kind::Write,
            run: render,
        },
        Tool {
            name: "render_wait",
            title: "Render and wait until finished",
            description: "Starts rendering the project (same options as `render`) and in headless mode waits synchronously until finished or `timeout_sec` (default 300), returning final status, elapsed time, and output file size. In --live mode starts asynchronously and returns immediately so the UI stays responsive.",
            properties: || {
                json!({
                    "path": arg("string", "The file (a full path)."),
                    "template": arg("string", "The template's id or name."),
                    "from": arg("number", "Where to start (seconds)."),
                    "to": arg("number", "Where to end (seconds)."),
                    "overwrite": arg("boolean", "Write over a file that is there."),
                    "timeout_sec": arg("integer", "Maximum seconds to wait in headless mode (5-3600, default 300)."),
                })
            },
            required: &["path"],
            kind: Kind::Write,
            run: render_wait,
        },
        Tool {
            name: "render_status",
            title: "Render status",
            description: "How the last render goes: starting, running, done, failed or cancelled, its progress from 0 to 1, the time it took, its error, its files.",
            properties: || json!({}),
            required: &[],
            kind: Kind::Read,
            run: render_status,
        },
        Tool {
            name: "cancel_render",
            title: "Cancel the render",
            description: "Cancels the render going on (its file is deleted).",
            properties: || json!({}),
            required: &[],
            kind: Kind::Edit,
            run: cancel_render,
        },
    ]
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_picture_shrinks_to_the_averages() {
        // 4 × 2, two halves: black and white.
        let mut rgba = Vec::new();
        for _ in 0..2 {
            for x in 0..4 {
                let v = if x < 2 { 0 } else { 255 };
                rgba.extend([v, v, v, 255]);
            }
        }
        let (w, h, out) = super::shrink(4, 2, &rgba, 2);
        assert_eq!((w, h), (2, 1));
        assert_eq!(out, [0, 0, 0, 255, 255, 255, 255, 255]);
        let (w, _, same) = super::shrink(4, 2, &rgba, 8);
        assert_eq!(w, 4);
        assert_eq!(same, rgba);
    }
}
