use crate::model::{ClipEvent, ClipFx, TextGenerator};
use image::{Rgba, RgbaImage};
use rayon::prelude::*;
use std::sync::OnceLock;

#[inline]
fn sanitize(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

#[inline]
fn f32_to_u8(v: f32) -> u8 {
    if !v.is_finite() {
        return 0;
    }
    v.round().clamp(0.0, 255.0) as u8
}

/// Cached system bold font for real-time preview of Text Generator overlay clips.
fn preview_font() -> Option<&'static fontdue::Font> {
    static FONT: OnceLock<Option<fontdue::Font>> = OnceLock::new();
    FONT.get_or_init(|| {
        let mut cands = Vec::new();
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let d = std::path::PathBuf::from(local).join("Microsoft\\Windows\\Fonts");
            cands.push(d.join("proximanova_black.ttf"));
            cands.push(d.join("Morrison-Black.ttf"));
        }
        cands.push(std::path::PathBuf::from(r"C:\Windows\Fonts\ariblk.ttf"));
        cands.push(std::path::PathBuf::from(r"C:\Windows\Fonts\arialbd.ttf"));
        cands.push(std::path::PathBuf::from(
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        ));

        for p in cands {
            if let Ok(bytes) = std::fs::read(&p) {
                if let Ok(f) = fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()) {
                    return Some(f);
                }
            }
        }
        None
    })
    .as_ref()
}

/// Applies real-time Pan/Crop, Mirror, Pixelate, Chroma Aberration, Shake, Blur, Sharpen,
/// Color Grading (Hue/Temp/Grayscale/Invert), Glow, Vignette, Flash & Fade matching the GPU GLSL preview pipeline 1:1.
pub fn apply_live_clip_fx(
    src: &RgbaImage,
    clip: &ClipEvent,
    local_time_sec: f64,
    bypass_fx: bool,
) -> RgbaImage {
    let h = src.height();
    if src.width() == 0 || h == 0 {
        return src.clone();
    }

    let t_norm = (local_time_sec / clip.duration_sec.max(0.01)).clamp(0.0, 1.0) as f32;
    let (pc_zoom, pc_pan_x, pc_pan_y, pc_rot_deg) = clip.pan_crop.eval(t_norm);

    let (mut img, mut bounds_mask) =
        if !bypass_fx && has_transform(pc_zoom, pc_pan_x, pc_pan_y, pc_rot_deg, &clip.fx) {
            let (xformed, mask) = apply_pan_crop_and_shake(
                src,
                pc_zoom,
                pc_pan_x,
                pc_pan_y,
                pc_rot_deg,
                &clip.fx,
                local_time_sec,
            );
            (xformed, Some(mask))
        } else {
            (src.clone(), None)
        };

    if !bypass_fx && clip.fx.enabled {
        if clip.fx.mirror_x || clip.fx.mirror_y {
            apply_mirror(&mut img, bounds_mask.as_deref_mut(), clip.fx.mirror_x, clip.fx.mirror_y);
        }

        let pixelate = sanitize(clip.fx.pixelate, 0.0).clamp(0.0, 1.0);
        if pixelate > 0.005 {
            apply_pixelate(&mut img, pixelate);
        }

        let chroma = sanitize(clip.fx.chroma_aberration, 0.0).clamp(0.0, 1.0);
        if chroma > 0.005 {
            apply_chroma_aberration(&mut img, chroma);
        }

        let blur_radius = sanitize(clip.fx.blur_radius, 0.0).clamp(0.0, 32.0);
        if blur_radius > 0.25 {
            let s = (h as f32 / 1080.0).max(0.3);
            img = fast_box_blur(&img, (blur_radius * s).max(0.5));
        }

        let sharpen = sanitize(clip.fx.sharpen, 0.0).clamp(0.0, 3.0);
        if sharpen > 0.02 {
            apply_unsharp(&mut img, sharpen);
        }

        // Color grading (brightness/contrast/gamma/sat/hue/temp/grayscale/invert) + Vignette + Flash
        apply_grade_vignette_flash(&mut img, &clip.fx, local_time_sec);

        let glow_intensity = sanitize(clip.fx.glow_intensity, 0.0).clamp(0.0, 3.0);
        if clip.fx.glow_enabled && glow_intensity > 0.01 {
            let s = (h as f32 / 1080.0).max(0.3);
            let glow_radius = sanitize(clip.fx.glow_radius, 10.0).clamp(0.0, 64.0);
            apply_vegas_glow(
                &mut img,
                sanitize(clip.fx.glow_threshold, 0.65).clamp(0.0, 0.98),
                glow_intensity,
                (glow_radius * s).max(1.0),
            );
        }
    }

    // Re-apply anti-aliased out-of-bounds mask so brightness/contrast/flash never tint black bars
    if let Some(ref mask) = bounds_mask {
        img.as_mut()
            .par_chunks_mut(4)
            .enumerate()
            .for_each(|(i, px)| {
                let m = mask[i];
                if m == 0 {
                    px[0] = 0;
                    px[1] = 0;
                    px[2] = 0;
                } else if m < 255 {
                    let f = m as f32 / 255.0;
                    px[0] = f32_to_u8(px[0] as f32 * f);
                    px[1] = f32_to_u8(px[1] as f32 * f);
                    px[2] = f32_to_u8(px[2] as f32 * f);
                }
                px[3] = 255;
            });
    }

    // Apply clip fade in / fade out envelope
    let fade = compute_fade_factor(clip, local_time_sec);
    if fade < 0.999 {
        img.as_mut().par_chunks_mut(4).for_each(|px| {
            px[0] = f32_to_u8(px[0] as f32 * fade);
            px[1] = f32_to_u8(px[1] as f32 * fade);
            px[2] = f32_to_u8(px[2] as f32 * fade);
        });
    }

    img
}

pub fn compute_fade_factor(clip: &ClipEvent, local_t: f64) -> f32 {
    let t = local_t.max(0.0);
    let mut f = 1.0f64;
    if clip.fade_in_sec > 0.005 && t < clip.fade_in_sec {
        f *= (t / clip.fade_in_sec).clamp(0.0, 1.0);
    }
    let rem = (clip.duration_sec - t).max(0.0);
    if clip.fade_out_sec > 0.005 && rem < clip.fade_out_sec {
        f *= (rem / clip.fade_out_sec).clamp(0.0, 1.0);
    }
    (f as f32).clamp(0.0, 1.0)
}

/// Blends two frames together for VEGAS auto-crossfade or frame blending.
pub fn blend_frames(a: &RgbaImage, b: &RgbaImage, weight_b: f32) -> RgbaImage {
    let w = a.width().min(b.width());
    let h = a.height().min(b.height());
    let mut out = RgbaImage::new(w, h);
    if w == 0 || h == 0 {
        return out;
    }
    let wb = sanitize(weight_b, 0.0).clamp(0.0, 1.0);
    let wa = 1.0 - wb;
    let ra = a.as_raw();
    let rb = b.as_raw();
    let aw = a.width() as usize;
    let bw = b.width() as usize;
    let ow = w as usize;

    out.as_mut()
        .par_chunks_mut(ow * 4)
        .enumerate()
        .for_each(|(y, drow)| {
            let arow = &ra[y * aw * 4..];
            let brow = &rb[y * bw * 4..];
            for x in 0..ow {
                let idx = x * 4;
                drow[idx] = f32_to_u8(arow[idx] as f32 * wa + brow[idx] as f32 * wb);
                drow[idx + 1] = f32_to_u8(arow[idx + 1] as f32 * wa + brow[idx + 1] as f32 * wb);
                drow[idx + 2] = f32_to_u8(arow[idx + 2] as f32 * wa + brow[idx + 2] as f32 * wb);
                drow[idx + 3] = 255;
            }
        });
    out
}

/// Composites an upper straight-alpha track frame (with alpha & track opacity) over the base canvas.
pub fn composite_over(base: &mut RgbaImage, top: &RgbaImage, opacity: f32) {
    let w = base.width().min(top.width());
    let h = base.height().min(top.height());
    if w == 0 || h == 0 {
        return;
    }
    let op = sanitize(opacity, 1.0).clamp(0.0, 1.0);
    if op <= 0.001 {
        return;
    }
    let top_raw = top.as_raw();
    let tw = top.width() as usize;
    let bw = base.width() as usize;
    base.as_mut()
        .par_chunks_mut(bw * 4)
        .take(h as usize)
        .enumerate()
        .for_each(|(y, row)| {
            let trow = &top_raw[y * tw * 4..];
            for x in 0..w as usize {
                let idx = x * 4;
                let a = (trow[idx + 3] as f32 / 255.0) * op;
                if a <= 0.001 {
                    continue;
                }
                let inv = 1.0 - a;
                row[idx] = f32_to_u8(row[idx] as f32 * inv + trow[idx] as f32 * a);
                row[idx + 1] = f32_to_u8(row[idx + 1] as f32 * inv + trow[idx + 1] as f32 * a);
                row[idx + 2] = f32_to_u8(row[idx + 2] as f32 * inv + trow[idx + 2] as f32 * a);
            }
        });
}

/// Renders a Text Generator clip onto a transparent straight-alpha RGBA image for live compositing.
pub fn render_text_generator(tg: &TextGenerator, w: u32, h: u32, opacity: f32) -> RgbaImage {
    let mut canvas = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 0]));
    let op = sanitize(opacity, 1.0).clamp(0.0, 1.0);
    if w == 0 || h == 0 || op <= 0.001 {
        return canvas;
    }
    let Some(font) = preview_font() else {
        return canvas;
    };
    if tg.text.trim().is_empty() {
        return canvas;
    }

    let scale = h as f32 / 1080.0;
    let px = (sanitize(tg.font_size, 110.0).clamp(8.0, 600.0) * scale).max(12.0);
    let mut cursor_x = 0.0f32;
    let mut prev: Option<char> = None;
    let mut glyphs = Vec::new();
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;

    for ch in tg.text.chars() {
        if let Some(p) = prev {
            if let Some(k) = font.horizontal_kern(p, ch, px) {
                cursor_x += k;
            }
        }
        let (m, bmp) = font.rasterize(ch, px);
        if m.width > 0 && m.height > 0 {
            let gx = cursor_x + m.xmin as f32;
            let gy = -(m.ymin as f32 + m.height as f32);
            min_x = min_x.min(gx);
            min_y = min_y.min(gy);
            max_x = max_x.max(gx + m.width as f32);
            max_y = max_y.max(gy + m.height as f32);
            glyphs.push((gx, gy, m.width, m.height, bmp));
        }
        cursor_x += m.advance_width;
        prev = Some(ch);
    }

    if glyphs.is_empty() {
        return canvas;
    }

    let tw = (max_x - min_x).max(1.0);
    let th = (max_y - min_y).max(1.0);
    let ox = sanitize(tg.pos_x, 0.5) * w as f32 - tw * 0.5;
    let oy = sanitize(tg.pos_y, 0.5) * h as f32 - th * 0.5;

    // Optional soft drop shadow (straight-alpha black)
    if tg.shadow {
        let sh_off = (4.0 * scale).round() as i32;
        for (gx, gy, gw, gh, bmp) in &glyphs {
            let sx0 = (ox + gx - min_x).round() as i32 + sh_off;
            let sy0 = (oy + gy - min_y).round() as i32 + sh_off;
            for py in 0..*gh {
                let dy = sy0 + py as i32;
                if dy < 0 || dy >= h as i32 {
                    continue;
                }
                for px_i in 0..*gw {
                    let dx = sx0 + px_i as i32;
                    if dx < 0 || dx >= w as i32 {
                        continue;
                    }
                    let a = (bmp[py * gw + px_i] as f32 / 255.0) * 0.55 * op;
                    if a > 0.005 {
                        let dst = canvas.get_pixel_mut(dx as u32, dy as u32);
                        let dst_a = dst[3] as f32 / 255.0;
                        let out_a = (a + dst_a * (1.0 - a)).min(1.0);
                        dst[3] = f32_to_u8(out_a * 255.0);
                    }
                }
            }
        }
    }

    // Main gradient text composited in true straight-alpha Porter-Duff over (zero dark edge halo)
    for (gx, gy, gw, gh, bmp) in &glyphs {
        let sx0 = (ox + gx - min_x).round() as i32;
        let sy0 = (oy + gy - min_y).round() as i32;
        for py in 0..*gh {
            let dy = sy0 + py as i32;
            if dy < 0 || dy >= h as i32 {
                continue;
            }
            for px_i in 0..*gw {
                let dx = sx0 + px_i as i32;
                if dx < 0 || dx >= w as i32 {
                    continue;
                }
                let cov = bmp[py * gw + px_i] as f32 / 255.0;
                let a = cov * op;
                if a <= 0.005 {
                    continue;
                }
                let t = ((dx as f32 - ox) / tw).clamp(0.0, 1.0);
                let r = tg.color_start[0] as f32
                    + (tg.color_end[0] as f32 - tg.color_start[0] as f32) * t;
                let g = tg.color_start[1] as f32
                    + (tg.color_end[1] as f32 - tg.color_start[1] as f32) * t;
                let b = tg.color_start[2] as f32
                    + (tg.color_end[2] as f32 - tg.color_start[2] as f32) * t;
                let dst = canvas.get_pixel_mut(dx as u32, dy as u32);
                let dst_a = dst[3] as f32 / 255.0;
                let inv = 1.0 - a;
                let out_a = (a + dst_a * inv).min(1.0);
                if out_a > 1e-4 {
                    let dst_w = dst_a * inv;
                    dst[0] = f32_to_u8((r * a + dst[0] as f32 * dst_w) / out_a);
                    dst[1] = f32_to_u8((g * a + dst[1] as f32 * dst_w) / out_a);
                    dst[2] = f32_to_u8((b * a + dst[2] as f32 * dst_w) / out_a);
                    dst[3] = f32_to_u8(out_a * 255.0);
                }
            }
        }
    }

    canvas
}

fn has_transform(zoom: f32, pan_x: f32, pan_y: f32, rot_deg: f32, fx: &ClipFx) -> bool {
    (sanitize(zoom, 1.0) - 1.0).abs() > 0.002
        || sanitize(pan_x, 0.0).abs() > 0.001
        || sanitize(pan_y, 0.0).abs() > 0.001
        || sanitize(rot_deg, 0.0).abs() > 0.05
        || (fx.enabled && sanitize(fx.shake_intensity, 0.0) > 0.005)
}

/// Bilinear Pan/Crop + procedural Beat Shake with clean black out-of-bounds and AA border mask.
fn apply_pan_crop_and_shake(
    src: &RgbaImage,
    pc_zoom: f32,
    pc_pan_x: f32,
    pc_pan_y: f32,
    pc_rot_deg: f32,
    fx: &ClipFx,
    local_t: f64,
) -> (RgbaImage, Vec<u8>) {
    let w = src.width();
    let h = src.height();
    let wu = w as usize;
    let hu = h as usize;
    let wf = w as f32;
    let hf = h as f32;

    // Procedural damped beat-impact camera shake (matches GPU uniforms 1:1)
    let (sh_x, sh_y, sh_rot, sh_zoom) = if fx.enabled && fx.shake_intensity > 0.005 {
        let t = local_t.max(0.0) as f32;
        let decay = (-t * 4.5).exp().max(0.15);
        let amp = sanitize(fx.shake_intensity, 0.0).clamp(0.0, 2.0) * decay;
        let f = sanitize(fx.shake_freq, 18.0).clamp(0.5, 60.0);
        let sx = (t * f * 6.283_185_5).sin() * amp * 0.035;
        let sy = (t * f * 7.917 + 1.3).cos() * amp * 0.035;
        let sr = (t * f * 5.13 + 0.7).sin() * amp * 2.8;
        let sz = 1.0 + amp * 0.08;
        (sx, sy, sr, sz)
    } else {
        (0.0, 0.0, 0.0, 1.0)
    };

    let zoom = (sanitize(pc_zoom, 1.0) * sh_zoom).clamp(0.2, 10.0);
    let inv_zoom = 1.0 / zoom;
    let rad = (sanitize(pc_rot_deg, 0.0) + sh_rot).to_radians();
    let (cr, sr) = (rad.cos(), rad.sin());
    let cx = wf * 0.5;
    let cy = hf * 0.5;
    let px_shift = (sanitize(pc_pan_x, 0.0) + sh_x) * wf;
    let py_shift = (sanitize(pc_pan_y, 0.0) + sh_y) * hf;

    let raw = src.as_raw();
    let max_x = (wu - 1) as f32;
    let max_y = (hu - 1) as f32;
    let mut out = RgbaImage::new(w, h);
    let mut mask = vec![0u8; wu * hu];

    out.as_mut()
        .par_chunks_mut(wu * 4)
        .zip(mask.par_chunks_mut(wu))
        .enumerate()
        .for_each(|(y, (row, mrow))| {
            let dy = ((y as f32 + 0.5) - cy) * inv_zoom;
            for x in 0..wu {
                let dx = ((x as f32 + 0.5) - cx) * inv_zoom;
                let sx_c = cx + dx * cr + dy * sr - px_shift;
                let sy_c = cy - dx * sr + dy * cr - py_shift;
                let didx = x * 4;

                if sx_c <= -0.5 || sx_c >= wf + 0.5 || sy_c <= -0.5 || sy_c >= hf + 0.5 {
                    row[didx] = 0;
                    row[didx + 1] = 0;
                    row[didx + 2] = 0;
                    row[didx + 3] = 255;
                    mrow[x] = 0;
                    continue;
                }

                // Exact 1.0 inside [0.5, wf - 0.5] x [0.5, hf - 0.5], smooth 1px AA at edges
                let cov_x = (sx_c + 0.5).min(wf + 0.5 - sx_c).clamp(0.0, 1.0);
                let cov_y = (sy_c + 0.5).min(hf + 0.5 - sy_c).clamp(0.0, 1.0);
                let cov = cov_x * cov_y;
                mrow[x] = f32_to_u8(cov * 255.0);

                // Bilinear sample matching GL_LINEAR
                let fx_c = (sx_c - 0.5).clamp(0.0, max_x);
                let fy_c = (sy_c - 0.5).clamp(0.0, max_y);
                let x0 = fx_c.floor() as usize;
                let y0 = fy_c.floor() as usize;
                let x1 = (x0 + 1).min(wu - 1);
                let y1 = (y0 + 1).min(hu - 1);
                let tx = fx_c - x0 as f32;
                let ty = fy_c - y0 as f32;
                let w00 = (1.0 - tx) * (1.0 - ty);
                let w10 = tx * (1.0 - ty);
                let w01 = (1.0 - tx) * ty;
                let w11 = tx * ty;

                let i00 = (y0 * wu + x0) * 4;
                let i10 = (y0 * wu + x1) * 4;
                let i01 = (y1 * wu + x0) * 4;
                let i11 = (y1 * wu + x1) * 4;

                for c in 0..3 {
                    let val = raw[i00 + c] as f32 * w00
                        + raw[i10 + c] as f32 * w10
                        + raw[i01 + c] as f32 * w01
                        + raw[i11 + c] as f32 * w11;
                    row[didx + c] = f32_to_u8(val);
                }
                row[didx + 3] = 255;
            }
        });
    (out, mask)
}

fn apply_mirror(img: &mut RgbaImage, mut mask: Option<&mut [u8]>, mirror_x: bool, mirror_y: bool) {
    let w = img.width() as usize;
    let h = img.height() as usize;
    if w == 0 || h == 0 {
        return;
    }
    let raw = img.as_mut();
    if mirror_x {
        raw.par_chunks_mut(w * 4).for_each(|row| {
            for x in 0..(w / 2) {
                let lx = x * 4;
                let rx = (w - 1 - x) * 4;
                for c in 0..4 {
                    row.swap(lx + c, rx + c);
                }
            }
        });
        if let Some(m) = mask.as_deref_mut() {
            m.par_chunks_mut(w).for_each(|row| row.reverse());
        }
    }
    if mirror_y {
        let row_bytes = w * 4;
        for y in 0..(h / 2) {
            let (top, bot) = raw.split_at_mut((h - 1 - y) * row_bytes);
            top[y * row_bytes..(y + 1) * row_bytes].swap_with_slice(&mut bot[..row_bytes]);
        }
        if let Some(m) = mask {
            for y in 0..(h / 2) {
                let (top, bot) = m.split_at_mut((h - 1 - y) * w);
                top[y * w..(y + 1) * w].swap_with_slice(&mut bot[..w]);
            }
        }
    }
}

fn apply_pixelate(img: &mut RgbaImage, pixelate: f32) {
    let w = img.width() as usize;
    let h = img.height() as usize;
    if w == 0 || h == 0 {
        return;
    }
    let res_scale = (h as f32 / 1080.0).max(0.3);
    let block_px = ((2.0 + pixelate.clamp(0.0, 1.0) * 46.0) * res_scale).max(2.0);
    let src = img.as_raw().to_vec();
    let max_x = (w - 1) as f32;
    let max_y = (h - 1) as f32;

    img.as_mut()
        .par_chunks_mut(w * 4)
        .enumerate()
        .for_each(|(y, row)| {
            let sy = ((((y as f32 + 0.5) / block_px).floor() + 0.5) * block_px)
                .floor()
                .clamp(0.0, max_y) as usize;
            let srow = &src[sy * w * 4..];
            for x in 0..w {
                let sx = ((((x as f32 + 0.5) / block_px).floor() + 0.5) * block_px)
                    .floor()
                    .clamp(0.0, max_x) as usize;
                let sidx = sx * 4;
                let didx = x * 4;
                row[didx] = srow[sidx];
                row[didx + 1] = srow[sidx + 1];
                row[didx + 2] = srow[sidx + 2];
                row[didx + 3] = 255;
            }
        });
}

#[inline]
fn sample_channel_bilinear(raw: &[u8], wu: usize, hu: usize, fx: f32, fy: f32, ch: usize) -> u8 {
    let x = fx.clamp(0.0, (wu - 1) as f32);
    let y = fy.clamp(0.0, (hu - 1) as f32);
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = (x0 + 1).min(wu - 1);
    let y1 = (y0 + 1).min(hu - 1);
    let tx = x - x0 as f32;
    let ty = y - y0 as f32;
    let w00 = (1.0 - tx) * (1.0 - ty);
    let w10 = tx * (1.0 - ty);
    let w01 = (1.0 - tx) * ty;
    let w11 = tx * ty;
    let v = raw[(y0 * wu + x0) * 4 + ch] as f32 * w00
        + raw[(y0 * wu + x1) * 4 + ch] as f32 * w10
        + raw[(y1 * wu + x0) * 4 + ch] as f32 * w01
        + raw[(y1 * wu + x1) * 4 + ch] as f32 * w11;
    f32_to_u8(v)
}

fn apply_chroma_aberration(img: &mut RgbaImage, chroma: f32) {
    let w = img.width() as usize;
    let h = img.height() as usize;
    if w == 0 || h == 0 {
        return;
    }
    let wf = w as f32;
    let hf = h as f32;
    let scale = chroma.clamp(0.0, 1.0) * 0.04;
    let src = img.as_raw().to_vec();

    img.as_mut()
        .par_chunks_mut(w * 4)
        .enumerate()
        .for_each(|(y, row)| {
            let v = (y as f32 + 0.5) / hf;
            let oy = (v - 0.5) * scale * hf;
            let fy = y as f32;
            for x in 0..w {
                let u = (x as f32 + 0.5) / wf;
                let ox = (u - 0.5) * scale * wf;
                let fx = x as f32;
                let didx = x * 4;
                row[didx] = sample_channel_bilinear(&src, w, h, fx - ox, fy - oy, 0);
                row[didx + 1] = src[(y * w + x) * 4 + 1];
                row[didx + 2] = sample_channel_bilinear(&src, w, h, fx + ox, fy + oy, 2);
                row[didx + 3] = 255;
            }
        });
}

fn apply_grade_vignette_flash(img: &mut RgbaImage, fx: &ClipFx, local_t: f64) {
    let w = img.width();
    let h = img.height();
    if w == 0 || h == 0 {
        return;
    }
    let wf = w as f32;
    let hf = h as f32;

    let brightness = sanitize(fx.brightness, 0.0).clamp(-1.0, 1.0);
    let contrast = sanitize(fx.contrast, 1.0).clamp(0.0, 4.0);
    let saturation = sanitize(fx.saturation, 1.0).clamp(0.0, 4.0);
    let gamma = sanitize(fx.gamma, 1.0).clamp(0.2, 3.0);
    let hue_shift = sanitize(fx.hue_shift, 0.0).clamp(-180.0, 180.0);
    let temperature = sanitize(fx.temperature, 0.0).clamp(-1.0, 1.0);
    let grayscale = sanitize(fx.grayscale, 0.0).clamp(0.0, 1.0);
    let invert = fx.invert;
    let vignette = sanitize(fx.vignette, 0.0).clamp(0.0, 1.0);
    let inv_gamma = 1.0 / gamma;
    let do_gamma = (gamma - 1.0).abs() > 0.005;
    let do_hue = hue_shift.abs() > 0.5;
    let hue_rad = hue_shift.to_radians();
    let (hue_cos, hue_sin) = (hue_rad.cos(), hue_rad.sin());
    let do_temp = temperature.abs() > 0.005;
    let do_gray = grayscale > 0.005;

    let flash_dur = sanitize(fx.flash_in_sec, 0.0).max(0.0);
    let flash_amt = if flash_dur > 0.005 && local_t >= 0.0 && local_t < flash_dur as f64 {
        (((1.0 - (local_t / flash_dur as f64) as f32).clamp(0.0, 1.0)).powf(1.8) * 0.85)
            .clamp(0.0, 1.0)
    } else {
        0.0
    };

    let need_work = brightness.abs() > 0.002
        || (contrast - 1.0).abs() > 0.005
        || (saturation - 1.0).abs() > 0.005
        || do_gamma
        || do_hue
        || do_temp
        || do_gray
        || invert
        || vignette > 0.005
        || flash_amt > 0.005;
    if !need_work {
        return;
    }

    img.as_mut()
        .par_chunks_mut((w as usize) * 4)
        .enumerate()
        .for_each(|(y, row)| {
            let ny = ((y as f32 + 0.5) / hf - 0.5) * 2.0;
            for x in 0..w as usize {
                let idx = x * 4;
                let mut r = ((row[idx] as f32 / 255.0 + brightness - 0.5) * contrast + 0.5)
                    .clamp(0.0, 1.0);
                let mut g = ((row[idx + 1] as f32 / 255.0 + brightness - 0.5) * contrast + 0.5)
                    .clamp(0.0, 1.0);
                let mut b = ((row[idx + 2] as f32 / 255.0 + brightness - 0.5) * contrast + 0.5)
                    .clamp(0.0, 1.0);

                if do_gamma {
                    r = if r > 1e-6 { r.powf(inv_gamma) } else { 0.0 };
                    g = if g > 1e-6 { g.powf(inv_gamma) } else { 0.0 };
                    b = if b > 1e-6 { b.powf(inv_gamma) } else { 0.0 };
                }

                let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                r = (luma + (r - luma) * saturation).clamp(0.0, 1.0);
                g = (luma + (g - luma) * saturation).clamp(0.0, 1.0);
                b = (luma + (b - luma) * saturation).clamp(0.0, 1.0);

                if do_hue {
                    const K: f32 = 0.577_350_27;
                    let k_dot = K * (r + g + b);
                    let cx = K * (b - g);
                    let cy = K * (r - b);
                    let cz = K * (g - r);
                    let one_minus_c = 1.0 - hue_cos;
                    let nr = r * hue_cos + cx * hue_sin + K * k_dot * one_minus_c;
                    let ng = g * hue_cos + cy * hue_sin + K * k_dot * one_minus_c;
                    let nb = b * hue_cos + cz * hue_sin + K * k_dot * one_minus_c;
                    r = nr.clamp(0.0, 1.0);
                    g = ng.clamp(0.0, 1.0);
                    b = nb.clamp(0.0, 1.0);
                }

                if do_temp {
                    r = (r * (1.0 + temperature * 0.28)).clamp(0.0, 1.0);
                    g = (g * (1.0 + temperature * 0.05)).clamp(0.0, 1.0);
                    b = (b * (1.0 - temperature * 0.28)).clamp(0.0, 1.0);
                }

                if do_gray {
                    let gluma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                    r += (gluma - r) * grayscale;
                    g += (gluma - g) * grayscale;
                    b += (gluma - b) * grayscale;
                }

                if invert {
                    r = 1.0 - r;
                    g = 1.0 - g;
                    b = 1.0 - b;
                }

                if vignette > 0.005 {
                    let nx = ((x as f32 + 0.5) / wf - 0.5) * 2.0;
                    let dist = (nx * nx + ny * ny).sqrt() * 0.707_106_77;
                    let v = ((dist - 0.35) / 0.75).clamp(0.0, 1.0);
                    let vm = (1.0 - v * v * vignette).clamp(0.0, 1.0);
                    r *= vm;
                    g *= vm;
                    b *= vm;
                }

                if flash_amt > 0.005 {
                    r += (1.0 - r) * flash_amt;
                    g += (1.0 - g) * flash_amt;
                    b += (1.0 - b) * flash_amt;
                }

                row[idx] = f32_to_u8(r.clamp(0.0, 1.0) * 255.0);
                row[idx + 1] = f32_to_u8(g.clamp(0.0, 1.0) * 255.0);
                row[idx + 2] = f32_to_u8(b.clamp(0.0, 1.0) * 255.0);
            }
        });
}

fn apply_unsharp(img: &mut RgbaImage, amount: f32) {
    let blurred = fast_box_blur(img, 1.5);
    let b_raw = blurred.as_raw();
    img.as_mut()
        .par_chunks_mut(4)
        .enumerate()
        .for_each(|(i, px)| {
            let idx = i * 4;
            for c in 0..3 {
                let orig = px[c] as f32;
                let blur = b_raw[idx + c] as f32;
                px[c] = f32_to_u8(orig + (orig - blur) * amount);
            }
        });
}

fn apply_vegas_glow(img: &mut RgbaImage, threshold: f32, intensity: f32, radius: f32) {
    let w = img.width();
    let h = img.height();
    if w == 0 || h == 0 {
        return;
    }
    let thresh = threshold.clamp(0.0, 0.98) * 255.0;
    let inv_span = 1.0 / (255.0 - thresh).max(5.1);
    let mut hi = RgbaImage::new(w, h);
    let src = img.as_raw();
    hi.as_mut()
        .par_chunks_mut(4)
        .enumerate()
        .for_each(|(i, dst)| {
            let idx = i * 4;
            let r = src[idx] as f32;
            let g = src[idx + 1] as f32;
            let b = src[idx + 2] as f32;
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            if luma > thresh {
                let k = ((luma - thresh) * inv_span).clamp(0.0, 1.0);
                dst[0] = f32_to_u8(r * k);
                dst[1] = f32_to_u8(g * k);
                dst[2] = f32_to_u8(b * k);
                dst[3] = 255;
            } else {
                dst[0] = 0;
                dst[1] = 0;
                dst[2] = 0;
                dst[3] = 255;
            }
        });
    let glow = fast_box_blur(&hi, radius);
    let glow_raw = glow.as_raw();
    let gain = intensity.clamp(0.0, 3.0) * 1.25;
    img.as_mut()
        .par_chunks_mut(4)
        .enumerate()
        .for_each(|(i, dst)| {
            let idx = i * 4;
            for c in 0..3 {
                // Screen-like luminous VEGAS Glow blend (matches GPU shader)
                let a = dst[c] as f32 / 255.0;
                let b = ((glow_raw[idx + c] as f32 / 255.0) * gain).clamp(0.0, 1.0);
                let res = 1.0 - (1.0 - a) * (1.0 - b);
                dst[c] = f32_to_u8(res.clamp(0.0, 1.0) * 255.0);
            }
        });
}

/// Exact-integer sliding-window separable box blur (zero floating-point drift or underflow).
fn fast_box_blur(src: &RgbaImage, radius: f32) -> RgbaImage {
    let w = src.width() as usize;
    let h = src.height() as usize;
    if w == 0 || h == 0 {
        return src.clone();
    }
    let r = (sanitize(radius, 1.0).round() as usize).clamp(1, 32);
    let raw = src.as_raw();
    let mut tmp = vec![0u8; w * h * 4];
    let mut out = RgbaImage::new(src.width(), src.height());
    let inv = 1.0 / (2 * r + 1) as f32;

    // Horizontal pass (parallel over rows, exact i32 accumulator)
    tmp.par_chunks_mut(w * 4).enumerate().for_each(|(y, drow)| {
        let srow = &raw[y * w * 4..(y + 1) * w * 4];
        let mut acc = [0i32; 3];
        for c in 0..3 {
            acc[c] = (r as i32 + 1) * srow[c] as i32;
            for j in 1..=r {
                acc[c] += srow[j.min(w - 1) * 4 + c] as i32;
            }
            drow[c] = f32_to_u8(acc[c] as f32 * inv);
        }
        drow[3] = 255;
        for x in 1..w {
            let add_x = (x + r).min(w - 1) * 4;
            let sub_x = x.saturating_sub(r + 1) * 4;
            let didx = x * 4;
            for c in 0..3 {
                acc[c] += srow[add_x + c] as i32 - srow[sub_x + c] as i32;
                drow[didx + c] = f32_to_u8(acc[c] as f32 * inv);
            }
            drow[didx + 3] = 255;
        }
    });

    // Vertical pass (row-major traversal with column accumulators for L1 cache locality)
    let dst = out.as_mut();
    let mut col_acc = vec![[0i32; 3]; w];
    for x in 0..w {
        let base = x * 4;
        for c in 0..3 {
            let mut sum = (r as i32 + 1) * tmp[base + c] as i32;
            for j in 1..=r {
                sum += tmp[j.min(h - 1) * w * 4 + base + c] as i32;
            }
            col_acc[x][c] = sum;
            dst[base + c] = f32_to_u8(sum as f32 * inv);
        }
        dst[base + 3] = 255;
    }
    for y in 1..h {
        let add_row = (y + r).min(h - 1) * w * 4;
        let sub_row = y.saturating_sub(r + 1) * w * 4;
        let dst_row = y * w * 4;
        for x in 0..w {
            let xo = x * 4;
            let acc = &mut col_acc[x];
            for c in 0..3 {
                acc[c] += tmp[add_row + xo + c] as i32 - tmp[sub_row + xo + c] as i32;
                dst[dst_row + xo + c] = f32_to_u8(acc[c] as f32 * inv);
            }
            dst[dst_row + xo + 3] = 255;
        }
    }
    out
}
