//! Built-in YouTube Thumbnail Studio.
//!
//! Captures the current preview frame at full resolution, applies radial zoom
//! blur, color pop (saturation/contrast/exposure), vignette, glowing rim frame,
//! optional PNG logo overlay with drop shadow, and TrueType title/subtitle text
//! rendered via Regas's built-in Titles & Text engine. Exports 1280×720 or
//! 1920×1080 PNG (with YouTube's 2 MB size check) or copies directly to the
//! clipboard.

use std::collections::BTreeMap;
use std::path::PathBuf;

use bv_timeline::{PluginFx, PluginParam, PluginValue};
use eframe::egui::{self, Color32, ColorImage, RichText, TextureHandle, TextureOptions, vec2};

use crate::app::BananaApp;
use crate::i18n::tr;
use crate::theme;

const PREVIEW_W: u32 = 640;
const PREVIEW_H: u32 = 360;
const YOUTUBE_MAX_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExportResolution {
    Hd720,
    FullHd1080,
}

impl ExportResolution {
    fn dims(self) -> (u32, u32) {
        match self {
            ExportResolution::Hd720 => (1280, 720),
            ExportResolution::FullHd1080 => (1920, 1080),
        }
    }

    fn label(self) -> &'static str {
        match self {
            ExportResolution::Hd720 => "1280×720 (YouTube Standard, < 2 MB PNG)",
            ExportResolution::FullHd1080 => "1920×1080 (Full HD)",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Params {
    // Background look
    zoom_blur: f32,
    zoom_cx: f32,
    zoom_cy: f32,
    saturation: f32,
    contrast: f32,
    exposure: f32,
    vignette: f32,
    // Outer glowing rim border
    rim_enabled: bool,
    rim_color: [u8; 3],
    rim_thickness: f32,
    rim_opacity: f32,
    // Title & subtitle (exact capitalization preserved)
    title: String,
    subtitle: String,
    font: String,
    title_size: f32,
    subtitle_size: f32,
    text_y: f32,
    title_color: [u8; 3],
    subtitle_color: [u8; 3],
    outline_width: f32,
    shadow_enabled: bool,
    // Logo overlay
    logo_x: f32,
    logo_y: f32,
    logo_scale: f32,
    logo_opacity: f32,
    logo_shadow: bool,
}

impl Default for Params {
    fn default() -> Params {
        Params {
            zoom_blur: 0.16,
            zoom_cx: 0.5,
            zoom_cy: 0.5,
            saturation: 1.28,
            contrast: 1.12,
            exposure: 0.04,
            vignette: 0.42,
            rim_enabled: true,
            rim_color: [80, 210, 255],
            rim_thickness: 0.016,
            rim_opacity: 0.65,
            title: String::new(),
            subtitle: String::new(),
            font: "Impact".to_string(),
            title_size: 46.0,
            subtitle_size: 22.0,
            text_y: 0.16,
            title_color: [255, 255, 255],
            subtitle_color: [120, 225, 255],
            outline_width: 5.5,
            shadow_enabled: true,
            logo_x: 0.12,
            logo_y: 0.16,
            logo_scale: 0.20,
            logo_opacity: 1.0,
            logo_shadow: true,
        }
    }
}

#[derive(Clone, Debug)]
struct RgbaImage {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

/// Interactive YouTube Thumbnail Studio dialog state.
pub(crate) struct ThumbnailStudio {
    source_full: RgbaImage,
    source_preview: RgbaImage,
    logo: Option<(PathBuf, RgbaImage)>,
    params: Params,
    rendered_for: Option<Params>,
    logo_revision: u64,
    rendered_logo_rev: u64,
    preview_tex: Option<TextureHandle>,
    export_res: ExportResolution,
    last_export_bytes: Option<usize>,
    status: Option<String>,
}

impl std::fmt::Debug for ThumbnailStudio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ThumbnailStudio")
            .field("source", &(self.source_full.width, self.source_full.height))
            .field("export_res", &self.export_res)
            .finish()
    }
}

impl ThumbnailStudio {
    pub(crate) fn from_frame(width: u32, height: u32, rgba: Vec<u8>) -> ThumbnailStudio {
        let source_full = RgbaImage {
            width,
            height,
            rgba,
        };
        let source_preview = resize_bilinear(&source_full, PREVIEW_W, PREVIEW_H);
        ThumbnailStudio {
            source_full,
            source_preview,
            logo: None,
            params: Params::default(),
            rendered_for: None,
            logo_revision: 0,
            rendered_logo_rev: 0,
            preview_tex: None,
            export_res: ExportResolution::Hd720,
            last_export_bytes: None,
            status: None,
        }
    }

    fn update_frame(&mut self, width: u32, height: u32, rgba: Vec<u8>) {
        self.source_full = RgbaImage {
            width,
            height,
            rgba,
        };
        self.source_preview = resize_bilinear(&self.source_full, PREVIEW_W, PREVIEW_H);
        self.rendered_for = None;
    }

    /// Shows the Thumbnail Studio window. Returns `false` when closed.
    pub(crate) fn show(&mut self, ctx: &egui::Context, app: &mut BananaApp) -> bool {
        let mut open = true;
        let mut grab_frame = false;
        let mut export_png = false;
        let mut copy_clip = false;
        let mut load_logo = false;
        let mut clear_logo = false;

        // Re-render preview when any parameter or logo changes.
        let needs_render = self.rendered_for.as_ref() != Some(&self.params)
            || self.rendered_logo_rev != self.logo_revision
            || self.preview_tex.is_none();
        if needs_render {
            let out = compose(
                &self.source_preview,
                self.logo.as_ref().map(|(_, img)| img),
                &self.params,
            );
            let ci = ColorImage::from_rgba_unmultiplied(
                [out.width as usize, out.height as usize],
                &out.rgba,
            );
            match &mut self.preview_tex {
                Some(t) => t.set(ci, TextureOptions::LINEAR),
                None => {
                    self.preview_tex =
                        Some(ctx.load_texture("yt-thumb-preview", ci, TextureOptions::LINEAR));
                }
            }
            self.rendered_for = Some(self.params.clone());
            self.rendered_logo_rev = self.logo_revision;
        }

        crate::floating::Window::new(tr("YouTube Thumbnail Studio"))
            .id(egui::Id::new("youtube-thumbnail-studio"))
            .open(&mut open)
            .default_size([920.0, 560.0])
            .min_size([760.0, 480.0])
            .collapsible(false)
            .show(ctx, |ui| {
                ui.columns(2, |cols| {
                    // Left column: live 16:9 preview + action bar.
                    cols[0].vertical(|ui| {
                        let avail_w = ui.available_width().max(260.0);
                        let preview_h = (avail_w * 9.0 / 16.0).min(340.0);
                        let preview_w = preview_h * 16.0 / 9.0;
                        if let Some(tex) = &self.preview_tex {
                            let (rect, _) = ui.allocate_exact_size(
                                vec2(preview_w, preview_h),
                                egui::Sense::hover(),
                            );
                            ui.painter().image(
                                tex.id(),
                                rect,
                                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                            // Subtle preview of YouTube's bottom-right timestamp badge.
                            let badge = egui::Rect::from_min_max(
                                rect.lerp_inside(vec2(0.84, 0.86)),
                                rect.lerp_inside(vec2(0.975, 0.965)),
                            );
                            ui.painter().rect_filled(
                                badge,
                                3.0,
                                Color32::from_rgba_unmultiplied(0, 0, 0, 175),
                            );
                            ui.painter().text(
                                badge.center(),
                                egui::Align2::CENTER_CENTER,
                                "10:02",
                                egui::FontId::proportional(11.0),
                                Color32::WHITE,
                            );
                        }
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            if ui.button(tr("Grab Current Frame")).clicked() {
                                grab_frame = true;
                            }
                            if ui.button(tr("Reset Look")).clicked() {
                                self.params = Params::default();
                            }
                        });
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label(tr("Export Size:"));
                            egui::ComboBox::from_id_salt("thumb-export-res")
                                .selected_text(self.export_res.label())
                                .show_ui(ui, |ui| {
                                    for res in [
                                        ExportResolution::Hd720,
                                        ExportResolution::FullHd1080,
                                    ] {
                                        ui.selectable_value(&mut self.export_res, res, res.label());
                                    }
                                });
                        });
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add(
                                    egui::Button::new(RichText::new(tr("Export PNG…")).strong())
                                        .min_size(vec2(120.0, 28.0)),
                                )
                                .clicked()
                            {
                                export_png = true;
                            }
                            if ui
                                .add(
                                    egui::Button::new(tr("Copy to Clipboard"))
                                        .min_size(vec2(120.0, 28.0)),
                                )
                                .clicked()
                            {
                                copy_clip = true;
                            }
                        });
                        if let Some(bytes) = self.last_export_bytes {
                            let kb = bytes as f64 / 1024.0;
                            let over = bytes > YOUTUBE_MAX_BYTES;
                            let color = if over {
                                Color32::from_rgb(255, 165, 90)
                            } else {
                                Color32::from_rgb(120, 225, 150)
                            };
                            let msg = if over {
                                format!(
                                    "Last PNG: {:.0} KB (over YouTube's 2 MB limit — use 1280×720)",
                                    kb
                                )
                            } else {
                                format!("Last PNG: {:.0} KB (under YouTube's 2 MB limit)", kb)
                            };
                            ui.label(RichText::new(msg).size(11.5).color(color));
                        }
                        if let Some(msg) = &self.status {
                            ui.label(RichText::new(msg).size(11.5).color(theme::text_dim()));
                        }
                    });

                    // Right column: scrollable studio controls.
                    egui::ScrollArea::vertical()
                        .id_salt("thumb-controls-scroll")
                        .show(&mut cols[1], |ui| {
                            ui.label(RichText::new(tr("Background & Pop")).strong().color(theme::banana()));
                            ui.add(
                                egui::Slider::new(&mut self.params.zoom_blur, 0.0..=0.5)
                                    .text(tr("Zoom Blur")),
                            );
                            ui.add(
                                egui::Slider::new(&mut self.params.saturation, 0.5..=2.0)
                                    .text(tr("Saturation")),
                            );
                            ui.add(
                                egui::Slider::new(&mut self.params.contrast, 0.7..=1.6)
                                    .text(tr("Contrast")),
                            );
                            ui.add(
                                egui::Slider::new(&mut self.params.exposure, -0.35..=0.35)
                                    .text(tr("Brightness")),
                            );
                            ui.add(
                                egui::Slider::new(&mut self.params.vignette, 0.0..=0.9)
                                    .text(tr("Vignette")),
                            );

                            ui.separator();
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut self.params.rim_enabled, tr("Outer Rim Frame"));
                                if self.params.rim_enabled {
                                    ui.color_edit_button_srgb(&mut self.params.rim_color);
                                }
                            });
                            if self.params.rim_enabled {
                                ui.add(
                                    egui::Slider::new(&mut self.params.rim_thickness, 0.004..=0.04)
                                        .text(tr("Rim Width")),
                                );
                                ui.add(
                                    egui::Slider::new(&mut self.params.rim_opacity, 0.1..=1.0)
                                        .text(tr("Rim Opacity")),
                                );
                            }

                            ui.separator();
                            ui.label(RichText::new(tr("Title & Subtitle")).strong().color(theme::banana()));
                            ui.horizontal(|ui| {
                                ui.label(tr("Title:"));
                                ui.text_edit_singleline(&mut self.params.title);
                            });
                            ui.horizontal(|ui| {
                                ui.label(tr("Subtitle:"));
                                ui.text_edit_singleline(&mut self.params.subtitle);
                            });
                            ui.horizontal(|ui| {
                                ui.label(tr("Font:"));
                                egui::ComboBox::from_id_salt("thumb-font-pick")
                                    .selected_text(&self.params.font)
                                    .show_ui(ui, |ui| {
                                        for f in [
                                            "Impact",
                                            "Arial Black",
                                            "Segoe UI",
                                            "Verdana",
                                            "Trebuchet MS",
                                            "Arial",
                                        ] {
                                            ui.selectable_value(
                                                &mut self.params.font,
                                                f.to_string(),
                                                f,
                                            );
                                        }
                                    });
                                ui.color_edit_button_srgb(&mut self.params.title_color);
                                ui.color_edit_button_srgb(&mut self.params.subtitle_color);
                            });
                            ui.add(
                                egui::Slider::new(&mut self.params.title_size, 18.0..=84.0)
                                    .text(tr("Title Size")),
                            );
                            if !self.params.subtitle.trim().is_empty() {
                                ui.add(
                                    egui::Slider::new(&mut self.params.subtitle_size, 12.0..=48.0)
                                        .text(tr("Subtitle Size")),
                                );
                            }
                            ui.add(
                                egui::Slider::new(&mut self.params.text_y, 0.08..=0.85)
                                    .text(tr("Text Height")),
                            );
                            ui.add(
                                egui::Slider::new(&mut self.params.outline_width, 0.0..=12.0)
                                    .text(tr("Outline")),
                            );
                            ui.checkbox(&mut self.params.shadow_enabled, tr("Drop Shadow"));

                            ui.separator();
                            ui.label(RichText::new(tr("PNG Logo Overlay")).strong().color(theme::banana()));
                            ui.horizontal(|ui| {
                                if ui.button(tr("Load PNG Logo…")).clicked() {
                                    load_logo = true;
                                }
                                if self.logo.is_some() && ui.button(tr("Remove")).clicked() {
                                    clear_logo = true;
                                }
                            });
                            if let Some((path, _)) = &self.logo {
                                let name = path
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("logo.png");
                                ui.label(RichText::new(name).size(11.0).color(theme::text_dim()));
                                ui.add(
                                    egui::Slider::new(&mut self.params.logo_x, 0.05..=0.95)
                                        .text(tr("Logo X")),
                                );
                                ui.add(
                                    egui::Slider::new(&mut self.params.logo_y, 0.05..=0.95)
                                        .text(tr("Logo Y")),
                                );
                                ui.add(
                                    egui::Slider::new(&mut self.params.logo_scale, 0.05..=0.65)
                                        .text(tr("Logo Size")),
                                );
                                ui.add(
                                    egui::Slider::new(&mut self.params.logo_opacity, 0.1..=1.0)
                                        .text(tr("Opacity")),
                                );
                                ui.checkbox(&mut self.params.logo_shadow, tr("Logo Shadow"));
                            }
                        });
                });
            });

        if grab_frame {
            if let Some((w, h, rgba)) = app.engine.snapshot(app.display_time(), [0.0, 0.0, 0.0, 1.0])
            {
                self.update_frame(w, h, rgba);
                self.status = Some("Captured current preview frame.".to_string());
            } else {
                self.status = Some("Could not capture current frame.".to_string());
            }
        }
        if load_logo
            && let Some(path) = rfd::FileDialog::new()
                .set_title(crate::i18n::os_text(tr("Select PNG Logo")))
                .add_filter(crate::i18n::os_text(tr("PNG Image")), &["png"])
                .pick_file()
        {
            match std::fs::read(&path)
                .map_err(|e| e.to_string())
                .and_then(|b| bv_png::decode(&b).map_err(|e| e.to_string()))
            {
                Ok(img) => {
                    let rgba = img.to_rgba8();
                    self.logo = Some((
                        path,
                        RgbaImage {
                            width: img.width,
                            height: img.height,
                            rgba,
                        },
                    ));
                    self.logo_revision = self.logo_revision.wrapping_add(1);
                    self.status = Some("Loaded PNG logo.".to_string());
                }
                Err(e) => {
                    self.status = Some(format!("Could not load PNG: {e}"));
                }
            }
        }
        if clear_logo {
            self.logo = None;
            self.logo_revision = self.logo_revision.wrapping_add(1);
        }
        if export_png || copy_clip {
            let (tw, th) = self.export_res.dims();
            let base = if self.source_full.width == tw && self.source_full.height == th {
                self.source_full.clone()
            } else {
                resize_bilinear(&self.source_full, tw, th)
            };
            let final_img = compose(&base, self.logo.as_ref().map(|(_, img)| img), &self.params);
            if copy_clip {
                let ci = ColorImage::from_rgba_unmultiplied(
                    [final_img.width as usize, final_img.height as usize],
                    &final_img.rgba,
                );
                ctx.copy_image(ci);
                self.status = Some(format!(
                    "Copied {}×{} thumbnail to clipboard.",
                    final_img.width, final_img.height
                ));
                app.notify(tr("Thumbnail copied to clipboard."));
            }
            if export_png
                && let Some(path) = rfd::FileDialog::new()
                    .set_title(crate::i18n::os_text(tr("Export YouTube Thumbnail")))
                    .add_filter(crate::i18n::os_text(tr("PNG Image")), &["png"])
                    .set_file_name("thumbnail.png")
                    .save_file()
            {
                // RGB8 PNG (opaque thumbnail): ~25% smaller than RGBA8, faster to stay < 2 MB.
                let png = bv_png::encode_rgb8_from_rgba(
                    final_img.width,
                    final_img.height,
                    &final_img.rgba,
                    6,
                );
                self.last_export_bytes = Some(png.len());
                match std::fs::write(&path, &png) {
                    Ok(()) => {
                        let kb = png.len() as f64 / 1024.0;
                        self.status = Some(format!("Saved {} ({:.0} KB)", path.display(), kb));
                        app.notify(trf!("Thumbnail saved to {}", path.display()));
                    }
                    Err(e) => {
                        self.status = Some(format!("Save failed: {e}"));
                        app.report_save_error(&path, &e);
                    }
                }
            }
        }

        open
    }
}

fn compose(base: &RgbaImage, logo: Option<&RgbaImage>, p: &Params) -> RgbaImage {
    let w = base.width.max(1);
    let h = base.height.max(1);
    let mut out = vec![0u8; (w * h * 4) as usize];
    let wf = w as f32;
    let hf = h as f32;
    let cx = p.zoom_cx * wf;
    let cy = p.zoom_cy * hf;
    let taps: usize = if p.zoom_blur > 0.005 { 10 } else { 1 };

    for y in 0..h {
        let ny = (y as f32 + 0.5) / hf;
        let dy = y as f32 - cy;
        let vy = (ny - 0.5) * 2.0;
        for x in 0..w {
            let nx = (x as f32 + 0.5) / wf;
            let dx = x as f32 - cx;
            let vx = (nx - 0.5) * 2.0;

            // 1. Radial zoom blur toward (cx, cy).
            let [mut r, mut g, mut b] = if taps == 1 {
                sample_bilinear(base, x as f32, y as f32)
            } else {
                let mut acc = [0.0f32; 3];
                let mut wsum = 0.0f32;
                for t in 0..taps {
                    let frac = t as f32 / (taps - 1) as f32;
                    let scale = 1.0 - p.zoom_blur * 0.28 * frac;
                    let sx = cx + dx * scale;
                    let sy = cy + dy * scale;
                    let weight = 1.0 - frac * 0.45;
                    let c = sample_bilinear(base, sx, sy);
                    acc[0] += c[0] * weight;
                    acc[1] += c[1] * weight;
                    acc[2] += c[2] * weight;
                    wsum += weight;
                }
                [acc[0] / wsum, acc[1] / wsum, acc[2] / wsum]
            };

            // 2. Exposure, contrast, saturation pop.
            r += p.exposure;
            g += p.exposure;
            b += p.exposure;
            r = (r - 0.5) * p.contrast + 0.5;
            g = (g - 0.5) * p.contrast + 0.5;
            b = (b - 0.5) * p.contrast + 0.5;
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            r = luma + (r - luma) * p.saturation;
            g = luma + (g - luma) * p.saturation;
            b = luma + (b - luma) * p.saturation;

            // 3. Soft radial vignette.
            if p.vignette > 0.001 {
                let dist2 = (vx * vx + vy * vy) * 0.5;
                let vig = (1.0 - dist2 * p.vignette).clamp(0.15, 1.0);
                r *= vig;
                g *= vig;
                b *= vig;
            }

            // 4. Outer glowing rim border.
            if p.rim_enabled && p.rim_thickness > 0.001 {
                let edge = nx.min(1.0 - nx).min(ny).min(1.0 - ny);
                if edge < p.rim_thickness * 2.2 {
                    let glow = (1.0 - edge / (p.rim_thickness * 2.2)).clamp(0.0, 1.0);
                    let a = (glow * glow * p.rim_opacity).clamp(0.0, 1.0);
                    let rc = f32::from(p.rim_color[0]) / 255.0;
                    let gc = f32::from(p.rim_color[1]) / 255.0;
                    let bc = f32::from(p.rim_color[2]) / 255.0;
                    r = r * (1.0 - a) + rc * a;
                    g = g * (1.0 - a) + gc * a;
                    b = b * (1.0 - a) + bc * a;
                }
            }

            let idx = ((y * w + x) * 4) as usize;
            out[idx] = (r.clamp(0.0, 1.0) * 255.0).round() as u8;
            out[idx + 1] = (g.clamp(0.0, 1.0) * 255.0).round() as u8;
            out[idx + 2] = (b.clamp(0.0, 1.0) * 255.0).round() as u8;
            out[idx + 3] = 255;
        }
    }

    // 5. Optional PNG logo overlay with drop shadow.
    if let Some(logo) = logo {
        blit_logo(&mut out, w, h, logo, p);
    }

    // 6. Optional Title & Subtitle rendered with Regas's TrueType Titles & Text engine.
    if !p.title.trim().is_empty()
        && let Some(layer) = render_text_layer(
            &p.title,
            &p.font,
            p.title_size,
            p.text_y,
            p.title_color,
            p.outline_width,
            p.shadow_enabled,
            w,
            h,
        )
    {
        alpha_blend_over(&mut out, &layer);
    }
    if !p.subtitle.trim().is_empty() {
        let sub_y = (p.text_y - (p.title_size * 0.0024).clamp(0.06, 0.22)).clamp(0.04, 0.90);
        if let Some(layer) = render_text_layer(
            &p.subtitle,
            &p.font,
            p.subtitle_size,
            sub_y,
            p.subtitle_color,
            (p.outline_width * 0.75).max(1.5),
            p.shadow_enabled,
            w,
            h,
        ) {
            alpha_blend_over(&mut out, &layer);
        }
    }

    RgbaImage {
        width: w,
        height: h,
        rgba: out,
    }
}

#[allow(clippy::too_many_arguments)]
fn render_text_layer(
    text: &str,
    font: &str,
    size: f32,
    location_y: f32,
    color: [u8; 3],
    outline_width: f32,
    shadow: bool,
    width: u32,
    height: u32,
) -> Option<Vec<u8>> {
    let mut params = BTreeMap::new();
    let num = |v: Vec<f64>| PluginParam {
        value: PluginValue::Num(v),
        keys: Vec::new(),
    };
    params.insert(
        "text".into(),
        PluginParam {
            value: PluginValue::Text(text.to_string()),
            keys: Vec::new(),
        },
    );
    params.insert(
        "font".into(),
        PluginParam {
            value: PluginValue::Text(font.to_string()),
            keys: Vec::new(),
        },
    );
    params.insert("size".into(), num(vec![f64::from(size)]));
    params.insert("bold".into(), num(vec![1.0]));
    params.insert("justification".into(), num(vec![1.0])); // Center
    params.insert("anchor".into(), num(vec![4.0])); // Center
    params.insert("location".into(), num(vec![0.5, f64::from(location_y)]));
    params.insert(
        "textColor".into(),
        num(vec![
            f64::from(color[0]) / 255.0,
            f64::from(color[1]) / 255.0,
            f64::from(color[2]) / 255.0,
            1.0,
        ]),
    );
    params.insert("background".into(), num(vec![0.0, 0.0, 0.0, 0.0]));
    params.insert("outlineWidth".into(), num(vec![f64::from(outline_width)]));
    params.insert("outlineColor".into(), num(vec![0.0, 0.0, 0.0, 1.0]));
    params.insert("shadowEnable".into(), num(vec![if shadow { 1.0 } else { 0.0 }]));
    params.insert("shadowColor".into(), num(vec![0.0, 0.0, 0.0, 0.85]));
    params.insert("shadowOffsetX".into(), num(vec![0.015]));
    params.insert("shadowOffsetY".into(), num(vec![0.018]));
    params.insert("shadowBlur".into(), num(vec![0.03]));

    let fx = PluginFx {
        id: bv_engine::plugins::TITLES_ID.to_string(),
        version: [2, 0],
        name: "Titles & Text".to_string(),
        params,
    };
    bv_engine::generator_sample(&fx, width, height)
}

fn blit_logo(dst: &mut [u8], w: u32, h: u32, logo: &RgbaImage, p: &Params) {
    let target_h = ((h as f32) * p.logo_scale).round().max(4.0) as u32;
    let aspect = logo.width.max(1) as f32 / logo.height.max(1) as f32;
    let target_w = ((target_h as f32) * aspect).round().max(4.0) as u32;
    let scaled = resize_bilinear(logo, target_w, target_h);
    let cx = (p.logo_x * w as f32).round() as i32;
    let cy = (p.logo_y * h as f32).round() as i32;
    let x0 = cx - (target_w as i32) / 2;
    let y0 = cy - (target_h as i32) / 2;
    let shadow_off = ((h as f32) * 0.012).round().max(2.0) as i32;

    if p.logo_shadow {
        for ly in 0..scaled.height {
            let dy = y0 + ly as i32 + shadow_off;
            if dy < 0 || dy >= h as i32 {
                continue;
            }
            for lx in 0..scaled.width {
                let dx = x0 + lx as i32 + shadow_off;
                if dx < 0 || dx >= w as i32 {
                    continue;
                }
                let si = ((ly * scaled.width + lx) * 4) as usize;
                let sa = (f32::from(scaled.rgba[si + 3]) / 255.0) * p.logo_opacity * 0.55;
                if sa <= 0.002 {
                    continue;
                }
                let di = ((dy as u32 * w + dx as u32) * 4) as usize;
                let inv = 1.0 - sa;
                dst[di] = (f32::from(dst[di]) * inv).round() as u8;
                dst[di + 1] = (f32::from(dst[di + 1]) * inv).round() as u8;
                dst[di + 2] = (f32::from(dst[di + 2]) * inv).round() as u8;
            }
        }
    }

    for ly in 0..scaled.height {
        let dy = y0 + ly as i32;
        if dy < 0 || dy >= h as i32 {
            continue;
        }
        for lx in 0..scaled.width {
            let dx = x0 + lx as i32;
            if dx < 0 || dx >= w as i32 {
                continue;
            }
            let si = ((ly * scaled.width + lx) * 4) as usize;
            let sa = (f32::from(scaled.rgba[si + 3]) / 255.0) * p.logo_opacity;
            if sa <= 0.002 {
                continue;
            }
            let di = ((dy as u32 * w + dx as u32) * 4) as usize;
            let inv = 1.0 - sa;
            for c in 0..3 {
                let v = f32::from(dst[di + c]) * inv + f32::from(scaled.rgba[si + c]) * sa;
                dst[di + c] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

fn alpha_blend_over(dst: &mut [u8], src: &[u8]) {
    for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
        let a = f32::from(s[3]) / 255.0;
        if a <= 0.002 {
            continue;
        }
        let inv = 1.0 - a;
        for c in 0..3 {
            let v = f32::from(d[c]) * inv + f32::from(s[c]) * a;
            d[c] = v.round().clamp(0.0, 255.0) as u8;
        }
    }
}

fn sample_bilinear(img: &RgbaImage, x: f32, y: f32) -> [f32; 3] {
    let x = x.clamp(0.0, (img.width - 1) as f32);
    let y = y.clamp(0.0, (img.height - 1) as f32);
    let x0 = x.floor() as u32;
    let y0 = y.floor() as u32;
    let x1 = (x0 + 1).min(img.width - 1);
    let y1 = (y0 + 1).min(img.height - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let px = |ix: u32, iy: u32| -> [f32; 3] {
        let i = ((iy * img.width + ix) * 4) as usize;
        [
            f32::from(img.rgba[i]) / 255.0,
            f32::from(img.rgba[i + 1]) / 255.0,
            f32::from(img.rgba[i + 2]) / 255.0,
        ]
    };
    let a = px(x0, y0);
    let b = px(x1, y0);
    let c = px(x0, y1);
    let d = px(x1, y1);
    let mut out = [0.0f32; 3];
    for ch in 0..3 {
        let top = a[ch] + (b[ch] - a[ch]) * fx;
        let bot = c[ch] + (d[ch] - c[ch]) * fx;
        out[ch] = top + (bot - top) * fy;
    }
    out
}

fn resize_bilinear(src: &RgbaImage, dst_w: u32, dst_h: u32) -> RgbaImage {
    let dst_w = dst_w.max(1);
    let dst_h = dst_h.max(1);
    let mut rgba = vec![0u8; (dst_w * dst_h * 4) as usize];
    let sx_scale = src.width as f32 / dst_w as f32;
    let sy_scale = src.height as f32 / dst_h as f32;
    for y in 0..dst_h {
        let sy = ((y as f32 + 0.5) * sy_scale - 0.5).clamp(0.0, (src.height - 1) as f32);
        let y0 = sy.floor() as u32;
        let y1 = (y0 + 1).min(src.height - 1);
        let fy = sy - y0 as f32;
        for x in 0..dst_w {
            let sx = ((x as f32 + 0.5) * sx_scale - 0.5).clamp(0.0, (src.width - 1) as f32);
            let x0 = sx.floor() as u32;
            let x1 = (x0 + 1).min(src.width - 1);
            let fx = sx - x0 as f32;
            let i00 = ((y0 * src.width + x0) * 4) as usize;
            let i10 = ((y0 * src.width + x1) * 4) as usize;
            let i01 = ((y1 * src.width + x0) * 4) as usize;
            let i11 = ((y1 * src.width + x1) * 4) as usize;
            let di = ((y * dst_w + x) * 4) as usize;
            for c in 0..4 {
                let top = f32::from(src.rgba[i00 + c]) * (1.0 - fx)
                    + f32::from(src.rgba[i10 + c]) * fx;
                let bot = f32::from(src.rgba[i01 + c]) * (1.0 - fx)
                    + f32::from(src.rgba[i11 + c]) * fx;
                rgba[di + c] = (top * (1.0 - fy) + bot * fy).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    RgbaImage {
        width: dst_w,
        height: dst_h,
        rgba,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compose_preserves_dimensions_and_opaque_alpha() {
        let img = RgbaImage {
            width: 32,
            height: 18,
            rgba: vec![120, 160, 200, 255].repeat(32 * 18),
        };
        let mut p = Params::default();
        p.title.clear();
        p.subtitle.clear();
        let out = compose(&img, None, &p);
        assert_eq!((out.width, out.height), (32, 18));
        assert_eq!(out.rgba.len(), 32 * 18 * 4);
        assert!(out.rgba.chunks_exact(4).all(|px| px[3] == 255));
    }
}
