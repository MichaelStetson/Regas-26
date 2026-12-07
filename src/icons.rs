use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Vec2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VegasIcon {
    NewProject,
    OpenProject,
    ImportMedia,
    Save,
    Gear,
    Undo,
    Redo,
    Split,
    Trash,
    Group,
    Ungroup,
    Magnet,
    Crossfade,
    Ripple,
    VideoTrack,
    AudioTrack,
    Marker,
    Render,
    // Transport
    Loop,
    GoStart,
    PrevFrame,
    Play,
    Pause,
    Stop,
    NextFrame,
    GoEnd,
    // Preview & UI
    FxBypass,
    SplitCompare,
    Grid,
    Camera,
    ZoomIn,
    ZoomOut,
    CloseX,
    Lock,
    DotsVert,
}

pub fn icon_button(ui: &mut egui::Ui, icon: VegasIcon, tip: &str) -> egui::Response {
    icon_button_sized(ui, icon, tip, true, false, None, Vec2::new(24.0, 22.0))
}

pub fn icon_button_sm(ui: &mut egui::Ui, icon: VegasIcon, tip: &str) -> egui::Response {
    icon_button_sized(ui, icon, tip, true, false, None, Vec2::new(20.0, 19.0))
}

pub fn icon_button_enabled(
    ui: &mut egui::Ui,
    enabled: bool,
    icon: VegasIcon,
    tip: &str,
) -> egui::Response {
    icon_button_sized(ui, icon, tip, enabled, false, None, Vec2::new(24.0, 22.0))
}

pub fn icon_toggle(
    ui: &mut egui::Ui,
    active: &mut bool,
    icon: VegasIcon,
    tip: &str,
) -> egui::Response {
    let resp = icon_button_sized(ui, icon, tip, true, *active, None, Vec2::new(24.0, 22.0));
    if resp.clicked() {
        *active = !*active;
    }
    resp
}

pub fn icon_toggle_sm(
    ui: &mut egui::Ui,
    active: &mut bool,
    icon: VegasIcon,
    tip: &str,
) -> egui::Response {
    let resp = icon_button_sized(ui, icon, tip, true, *active, None, Vec2::new(20.0, 19.0));
    if resp.clicked() {
        *active = !*active;
    }
    resp
}

pub fn icon_button_accent(
    ui: &mut egui::Ui,
    icon: VegasIcon,
    tip: &str,
    accent: Color32,
) -> egui::Response {
    icon_button_sized(ui, icon, tip, true, true, Some(accent), Vec2::new(24.0, 22.0))
}

fn icon_button_sized(
    ui: &mut egui::Ui,
    icon: VegasIcon,
    tip: &str,
    enabled: bool,
    active: bool,
    custom_bg: Option<Color32>,
    size: Vec2,
) -> egui::Response {
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let p = ui.painter();

    let bg = if let Some(c) = custom_bg {
        if resp.hovered() {
            Color32::from_rgb(
                c.r().saturating_add(16),
                c.g().saturating_add(16),
                c.b().saturating_add(16),
            )
        } else {
            c
        }
    } else if active {
        Color32::from_rgb(26, 115, 200)
    } else if !enabled {
        Color32::TRANSPARENT
    } else if resp.is_pointer_button_down_on() {
        Color32::from_rgb(24, 98, 172)
    } else if resp.hovered() {
        Color32::from_rgb(62, 62, 62)
    } else {
        Color32::TRANSPARENT
    };

    if bg != Color32::TRANSPARENT {
        p.rect_filled(rect, 2.0, bg);
    }
    if active {
        p.rect_stroke(
            rect,
            2.0,
            Stroke::new(1.0_f32, Color32::from_rgb(76, 168, 245)),
            egui::StrokeKind::Inside,
        );
    } else if resp.hovered() && enabled {
        p.rect_stroke(
            rect,
            2.0,
            Stroke::new(1.0_f32, Color32::from_rgb(86, 86, 86)),
            egui::StrokeKind::Inside,
        );
    }

    let fg = if !enabled {
        Color32::from_rgb(92, 92, 92)
    } else if active || custom_bg.is_some() {
        Color32::WHITE
    } else {
        Color32::from_rgb(210, 210, 210)
    };

    paint_icon(p, rect.shrink(3.8), icon, fg);
    resp.on_hover_text(tip)
}

pub fn icon_text_button(
    ui: &mut egui::Ui,
    icon: VegasIcon,
    label: &str,
    tip: &str,
    bg: Color32,
) -> egui::Response {
    let text_w = label.len() as f32 * 6.5 + 10.0;
    let size = Vec2::new(22.0 + text_w, 21.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let p = ui.painter();

    let fill = if resp.hovered() {
        Color32::from_rgb(
            bg.r().saturating_add(16),
            bg.g().saturating_add(16),
            bg.b().saturating_add(16),
        )
    } else {
        bg
    };
    p.rect_filled(rect, 2.0, fill);
    p.rect_stroke(
        rect,
        2.0,
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 42)),
        egui::StrokeKind::Inside,
    );

    let icon_rect = Rect::from_min_size(rect.min + Vec2::new(4.5, 3.5), Vec2::splat(14.0));
    paint_icon(p, icon_rect, icon, Color32::WHITE);
    p.text(
        Pos2::new(icon_rect.right() + 4.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(11.0),
        Color32::WHITE,
    );
    resp.on_hover_text(tip)
}

pub fn paint_icon(p: &egui::Painter, r: Rect, icon: VegasIcon, col: Color32) {
    let s = Stroke::new(1.4_f32, col);
    let thin = Stroke::new(1.15_f32, col);
    let c = r.center();
    let w = r.width();
    let h = r.height();

    match icon {
        VegasIcon::NewProject => {
            let b = Rect::from_min_max(
                Pos2::new(r.left() + w * 0.16, r.top() + 0.5),
                Pos2::new(r.right() - w * 0.16, r.bottom() - 0.5),
            );
            p.rect_stroke(b, 0.5, thin, egui::StrokeKind::Inside);
            p.line_segment(
                [Pos2::new(b.right() - 4.0, b.top()), Pos2::new(b.right(), b.top() + 4.0)],
                thin,
            );
        }
        VegasIcon::OpenProject => {
            let body = Rect::from_min_max(
                Pos2::new(r.left() + 0.5, r.top() + h * 0.28),
                Pos2::new(r.right() - 0.5, r.bottom() - 1.0),
            );
            let tab = Rect::from_min_max(
                Pos2::new(r.left() + 0.5, r.top() + h * 0.14),
                Pos2::new(r.left() + w * 0.45, r.top() + h * 0.30),
            );
            p.rect_filled(tab, 0.5, col);
            p.rect_stroke(body, 0.5, thin, egui::StrokeKind::Inside);
        }
        VegasIcon::Gear => {
            let rad = (w.min(h) * 0.30).max(2.6);
            p.circle_stroke(c, rad, s);
            p.circle_filled(c, (rad * 0.36).max(1.2), col);
            for k in 0..8 {
                let ang = k as f32 * std::f32::consts::FRAC_PI_4;
                let dir = Vec2::new(ang.cos(), ang.sin());
                p.line_segment([c + dir * (rad + 0.5), c + dir * (rad + 2.6)], s);
            }
        }
        VegasIcon::Play => {
            let pts = vec![
                Pos2::new(r.left() + w * 0.22, r.top() + h * 0.12),
                Pos2::new(r.right() - w * 0.12, c.y),
                Pos2::new(r.left() + w * 0.22, r.bottom() - h * 0.12),
            ];
            p.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
        }
        VegasIcon::Pause => {
            let bw = (w * 0.24).max(2.3);
            let left_bar = Rect::from_min_max(
                Pos2::new(r.left() + w * 0.18, r.top() + h * 0.14),
                Pos2::new(r.left() + w * 0.18 + bw, r.bottom() - h * 0.14),
            );
            let right_bar = Rect::from_min_max(
                Pos2::new(r.right() - w * 0.18 - bw, r.top() + h * 0.14),
                Pos2::new(r.right() - w * 0.18, r.bottom() - h * 0.14),
            );
            p.rect_filled(left_bar, 0.5, col);
            p.rect_filled(right_bar, 0.5, col);
        }
        VegasIcon::Stop => {
            p.rect_filled(r.shrink(w * 0.18), 0.5, col);
        }
        VegasIcon::GoStart => {
            let bar = Rect::from_min_max(
                Pos2::new(r.left() + w * 0.14, r.top() + h * 0.16),
                Pos2::new(r.left() + w * 0.28, r.bottom() - h * 0.16),
            );
            p.rect_filled(bar, 0.0, col);
            let tri = vec![
                Pos2::new(r.right() - w * 0.14, r.top() + h * 0.16),
                Pos2::new(r.left() + w * 0.34, c.y),
                Pos2::new(r.right() - w * 0.14, r.bottom() - h * 0.16),
            ];
            p.add(egui::Shape::convex_polygon(tri, col, Stroke::NONE));
        }
        VegasIcon::GoEnd => {
            let bar = Rect::from_min_max(
                Pos2::new(r.right() - w * 0.28, r.top() + h * 0.16),
                Pos2::new(r.right() - w * 0.14, r.bottom() - h * 0.16),
            );
            p.rect_filled(bar, 0.0, col);
            let tri = vec![
                Pos2::new(r.left() + w * 0.14, r.top() + h * 0.16),
                Pos2::new(r.right() - w * 0.34, c.y),
                Pos2::new(r.left() + w * 0.14, r.bottom() - h * 0.16),
            ];
            p.add(egui::Shape::convex_polygon(tri, col, Stroke::NONE));
        }
        VegasIcon::PrevFrame => {
            let tri = vec![
                Pos2::new(r.left() + w * 0.14, c.y),
                Pos2::new(r.right() - w * 0.36, r.top() + h * 0.18),
                Pos2::new(r.right() - w * 0.36, r.bottom() - h * 0.18),
            ];
            p.add(egui::Shape::convex_polygon(tri, col, Stroke::NONE));
            p.line_segment(
                [
                    Pos2::new(r.right() - w * 0.18, r.top() + h * 0.2),
                    Pos2::new(r.right() - w * 0.18, r.bottom() - h * 0.2),
                ],
                s,
            );
        }
        VegasIcon::NextFrame => {
            let tri = vec![
                Pos2::new(r.right() - w * 0.14, c.y),
                Pos2::new(r.left() + w * 0.36, r.top() + h * 0.18),
                Pos2::new(r.left() + w * 0.36, r.bottom() - h * 0.18),
            ];
            p.add(egui::Shape::convex_polygon(tri, col, Stroke::NONE));
            p.line_segment(
                [
                    Pos2::new(r.left() + w * 0.18, r.top() + h * 0.2),
                    Pos2::new(r.left() + w * 0.18, r.bottom() - h * 0.2),
                ],
                s,
            );
        }
        VegasIcon::Loop => {
            let b = r.shrink2(Vec2::new(w * 0.1, h * 0.2));
            p.rect_stroke(b, 3.0, thin, egui::StrokeKind::Inside);
            let tip = Pos2::new(b.right() - 1.0, b.top());
            p.line_segment([tip, tip + Vec2::new(-3.2, -2.2)], thin);
            p.line_segment([tip, tip + Vec2::new(-3.2, 2.2)], thin);
        }
        VegasIcon::ImportMedia => {
            let body = Rect::from_min_max(
                Pos2::new(r.left() + 0.5, r.top() + h * 0.26),
                Pos2::new(r.right() - 0.5, r.bottom() - 0.5),
            );
            let tab = Rect::from_min_max(
                Pos2::new(r.left() + 0.5, r.top() + h * 0.12),
                Pos2::new(r.left() + w * 0.48, r.top() + h * 0.30),
            );
            p.rect_filled(tab, 0.5, col);
            p.rect_stroke(body, 0.5, thin, egui::StrokeKind::Inside);
            p.line_segment([Pos2::new(c.x - 2.8, body.center().y), Pos2::new(c.x + 2.8, body.center().y)], thin);
            p.line_segment([Pos2::new(c.x, body.center().y - 2.8), Pos2::new(c.x, body.center().y + 2.8)], thin);
        }
        VegasIcon::Save => {
            let b = r.shrink(0.8);
            p.rect_stroke(b, 0.8, thin, egui::StrokeKind::Inside);
            let top = Rect::from_min_max(
                Pos2::new(b.left() + w * 0.2, b.top()),
                Pos2::new(b.right() - w * 0.24, b.top() + h * 0.36),
            );
            p.rect_filled(top, 0.0, col);
            let bot = Rect::from_min_max(
                Pos2::new(b.left() + w * 0.2, b.bottom() - h * 0.36),
                Pos2::new(b.right() - w * 0.2, b.bottom()),
            );
            p.rect_stroke(bot, 0.0, thin, egui::StrokeKind::Inside);
        }
        VegasIcon::Undo => {
            let y1 = r.top() + h * 0.36;
            let y2 = r.bottom() - h * 0.22;
            p.line_segment([Pos2::new(r.left() + w * 0.2, y1), Pos2::new(r.right() - w * 0.2, y1)], s);
            p.line_segment([Pos2::new(r.right() - w * 0.2, y1), Pos2::new(r.right() - w * 0.2, y2)], s);
            p.line_segment([Pos2::new(r.right() - w * 0.2, y2), Pos2::new(c.x, y2)], s);
            let tip = Pos2::new(r.left() + w * 0.16, y1);
            p.line_segment([tip, tip + Vec2::new(3.5, -3.0)], s);
            p.line_segment([tip, tip + Vec2::new(3.5, 3.0)], s);
        }
        VegasIcon::Redo => {
            let y1 = r.top() + h * 0.36;
            let y2 = r.bottom() - h * 0.22;
            p.line_segment([Pos2::new(r.left() + w * 0.2, y1), Pos2::new(r.right() - w * 0.2, y1)], s);
            p.line_segment([Pos2::new(r.left() + w * 0.2, y1), Pos2::new(r.left() + w * 0.2, y2)], s);
            p.line_segment([Pos2::new(r.left() + w * 0.2, y2), Pos2::new(c.x, y2)], s);
            let tip = Pos2::new(r.right() - w * 0.16, y1);
            p.line_segment([tip, tip + Vec2::new(-3.5, -3.0)], s);
            p.line_segment([tip, tip + Vec2::new(-3.5, 3.0)], s);
        }
        VegasIcon::Split => {
            let left_r = Rect::from_min_max(
                Pos2::new(r.left() + 0.5, r.top() + h * 0.24),
                Pos2::new(c.x - 2.0, r.bottom() - h * 0.24),
            );
            let right_r = Rect::from_min_max(
                Pos2::new(c.x + 2.0, r.top() + h * 0.24),
                Pos2::new(r.right() - 0.5, r.bottom() - h * 0.24),
            );
            p.rect_filled(left_r, 0.5, Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 150));
            p.rect_filled(right_r, 0.5, Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 150));
            p.line_segment(
                [Pos2::new(c.x, r.top()), Pos2::new(c.x, r.bottom())],
                Stroke::new(1.6_f32, Color32::from_rgb(76, 178, 255)),
            );
        }
        VegasIcon::Trash => {
            p.line_segment([Pos2::new(r.left() + 1.5, r.top() + h * 0.24), Pos2::new(r.right() - 1.5, r.top() + h * 0.24)], s);
            p.line_segment([Pos2::new(c.x - 2.2, r.top() + h * 0.1), Pos2::new(c.x + 2.2, r.top() + h * 0.1)], s);
            let can = Rect::from_min_max(
                Pos2::new(r.left() + 2.5, r.top() + h * 0.26),
                Pos2::new(r.right() - 2.5, r.bottom() - 0.8),
            );
            p.rect_stroke(can, 0.8, thin, egui::StrokeKind::Inside);
        }
        VegasIcon::Group => {
            let l1 = Rect::from_min_max(
                Pos2::new(r.left() + 0.5, c.y - 2.6),
                Pos2::new(c.x + 1.2, c.y + 2.6),
            );
            let l2 = Rect::from_min_max(
                Pos2::new(c.x - 1.2, c.y - 2.6),
                Pos2::new(r.right() - 0.5, c.y + 2.6),
            );
            p.rect_stroke(l1, 2.0, thin, egui::StrokeKind::Inside);
            p.rect_stroke(l2, 2.0, thin, egui::StrokeKind::Inside);
        }
        VegasIcon::Ungroup => {
            let l1 = Rect::from_min_max(Pos2::new(r.left() + 0.5, c.y - 2.6), Pos2::new(c.x - 1.0, c.y + 2.6));
            let l2 = Rect::from_min_max(Pos2::new(c.x + 1.0, c.y - 2.6), Pos2::new(r.right() - 0.5, c.y + 2.6));
            p.rect_stroke(l1, 2.0, thin, egui::StrokeKind::Inside);
            p.rect_stroke(l2, 2.0, thin, egui::StrokeKind::Inside);
            p.line_segment([Pos2::new(c.x - 1.5, r.top() + 1.5), Pos2::new(c.x + 1.5, r.bottom() - 1.5)], thin);
        }
        VegasIcon::Magnet => {
            let lx = r.left() + w * 0.24;
            let rx = r.right() - w * 0.24;
            let ty = r.top() + h * 0.16;
            let by = r.bottom() - h * 0.16;
            p.line_segment([Pos2::new(lx, ty), Pos2::new(lx, by - 2.0)], s);
            p.line_segment([Pos2::new(rx, ty), Pos2::new(rx, by - 2.0)], s);
            p.line_segment([Pos2::new(lx, by - 2.0), Pos2::new(c.x, by)], s);
            p.line_segment([Pos2::new(c.x, by), Pos2::new(rx, by - 2.0)], s);
            p.rect_filled(Rect::from_center_size(Pos2::new(lx, ty + 1.2), Vec2::new(2.8, 2.6)), 0.0, Color32::from_rgb(235, 95, 95));
            p.rect_filled(Rect::from_center_size(Pos2::new(rx, ty + 1.2), Vec2::new(2.8, 2.6)), 0.0, Color32::from_rgb(235, 95, 95));
        }
        VegasIcon::Crossfade => {
            let b = r.shrink(1.2);
            p.line_segment([b.left_bottom(), b.right_top()], s);
            p.line_segment([b.left_top(), b.right_bottom()], s);
        }
        VegasIcon::Ripple => {
            let b1 = Rect::from_min_max(Pos2::new(r.left() + 0.8, r.top() + 1.5), Pos2::new(r.left() + 5.0, r.top() + 6.5));
            let b2 = Rect::from_min_max(Pos2::new(r.right() - 5.2, r.top() + 1.5), Pos2::new(r.right() - 0.8, r.top() + 6.5));
            p.rect_filled(b1, 0.5, col);
            p.rect_filled(b2, 0.5, col);
            let ay = r.bottom() - 3.0;
            p.line_segment([Pos2::new(r.left() + 1.5, ay), Pos2::new(r.right() - 1.5, ay)], thin);
            p.line_segment([Pos2::new(r.left() + 1.5, ay), Pos2::new(r.left() + 4.2, ay - 2.2)], thin);
            p.line_segment([Pos2::new(r.left() + 1.5, ay), Pos2::new(r.left() + 4.2, ay + 2.2)], thin);
        }
        VegasIcon::VideoTrack => {
            let b = r.shrink2(Vec2::new(0.8, 1.8));
            p.rect_stroke(b, 0.8, Stroke::new(1.25_f32, Color32::from_rgb(138, 126, 192)), egui::StrokeKind::Inside);
            p.line_segment([Pos2::new(c.x - 2.6, c.y), Pos2::new(c.x + 2.6, c.y)], thin);
            p.line_segment([Pos2::new(c.x, c.y - 2.6), Pos2::new(c.x, c.y + 2.6)], thin);
        }
        VegasIcon::AudioTrack => {
            let rc = Color32::from_rgb(198, 134, 156);
            let rs = Stroke::new(1.5_f32, rc);
            p.line_segment([Pos2::new(r.left() + 1.5, c.y - 2.0), Pos2::new(r.left() + 1.5, c.y + 2.0)], rs);
            p.line_segment([Pos2::new(r.left() + 4.8, c.y - 4.8), Pos2::new(r.left() + 4.8, c.y + 4.8)], rs);
            p.line_segment([Pos2::new(r.left() + 8.0, c.y - 3.0), Pos2::new(r.left() + 8.0, c.y + 3.0)], rs);
            p.line_segment([Pos2::new(r.right() - 4.0, c.y), Pos2::new(r.right() - 0.5, c.y)], thin);
            p.line_segment([Pos2::new(r.right() - 2.2, c.y - 1.8), Pos2::new(r.right() - 2.2, c.y + 1.8)], thin);
        }
        VegasIcon::Marker => {
            let mc = Color32::from_rgb(240, 148, 42);
            p.line_segment([Pos2::new(r.left() + 3.0, r.top() + 1.0), Pos2::new(r.left() + 3.0, r.bottom() - 1.0)], Stroke::new(1.5_f32, mc));
            let flag = vec![
                Pos2::new(r.left() + 3.0, r.top() + 1.2),
                Pos2::new(r.right() - 1.0, r.top() + h * 0.32),
                Pos2::new(r.left() + 3.0, r.top() + h * 0.58),
            ];
            p.add(egui::Shape::convex_polygon(flag, mc, Stroke::NONE));
        }
        VegasIcon::Render => {
            let b = Rect::from_min_max(Pos2::new(r.left() + 0.8, r.top() + 1.8), Pos2::new(r.right() - 3.5, r.bottom() - 1.8));
            p.rect_stroke(b, 0.8, thin, egui::StrokeKind::Inside);
            p.line_segment([Pos2::new(c.x, c.y), Pos2::new(r.right() - 0.5, c.y)], s);
            p.line_segment([Pos2::new(r.right() - 0.5, c.y), Pos2::new(r.right() - 3.2, c.y - 2.6)], s);
            p.line_segment([Pos2::new(r.right() - 0.5, c.y), Pos2::new(r.right() - 3.2, c.y + 2.6)], s);
        }
        VegasIcon::FxBypass => {
            p.text(c, egui::Align2::CENTER_CENTER, "FX", egui::FontId::proportional(9.0), col);
            p.line_segment([r.left_bottom(), r.right_top()], Stroke::new(1.2_f32, Color32::from_rgb(235, 95, 95)));
        }
        VegasIcon::SplitCompare => {
            let b = r.shrink(0.8);
            p.rect_stroke(b, 0.8, thin, egui::StrokeKind::Inside);
            let right_half = Rect::from_min_max(Pos2::new(c.x, b.top()), b.max);
            p.rect_filled(right_half, 0.0, Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 140));
            p.line_segment([Pos2::new(c.x, b.top()), Pos2::new(c.x, b.bottom())], s);
        }
        VegasIcon::Grid => {
            let b = r.shrink(0.8);
            p.rect_stroke(b, 0.5, thin, egui::StrokeKind::Inside);
            let x1 = b.left() + b.width() / 3.0;
            let x2 = b.left() + b.width() * 2.0 / 3.0;
            let y1 = b.top() + b.height() / 3.0;
            let y2 = b.top() + b.height() * 2.0 / 3.0;
            p.line_segment([Pos2::new(x1, b.top()), Pos2::new(x1, b.bottom())], thin);
            p.line_segment([Pos2::new(x2, b.top()), Pos2::new(x2, b.bottom())], thin);
            p.line_segment([Pos2::new(b.left(), y1), Pos2::new(b.right(), y1)], thin);
            p.line_segment([Pos2::new(b.left(), y2), Pos2::new(b.right(), y2)], thin);
        }
        VegasIcon::Camera => {
            let body = Rect::from_min_max(
                Pos2::new(r.left() + 0.8, r.top() + h * 0.28),
                Pos2::new(r.right() - 0.8, r.bottom() - 1.2),
            );
            p.rect_stroke(body, 1.2, thin, egui::StrokeKind::Inside);
            p.circle_stroke(body.center(), (h * 0.22).max(2.2), thin);
            p.rect_filled(
                Rect::from_min_max(
                    Pos2::new(c.x - 2.6, r.top() + h * 0.12),
                    Pos2::new(c.x + 2.6, r.top() + h * 0.28),
                ),
                0.5,
                col,
            );
        }
        VegasIcon::ZoomIn => {
            p.line_segment([Pos2::new(c.x - 3.5, c.y), Pos2::new(c.x + 3.5, c.y)], s);
            p.line_segment([Pos2::new(c.x, c.y - 3.5), Pos2::new(c.x, c.y + 3.5)], s);
        }
        VegasIcon::ZoomOut => {
            p.line_segment([Pos2::new(c.x - 3.5, c.y), Pos2::new(c.x + 3.5, c.y)], s);
        }
        VegasIcon::CloseX => {
            let b = r.shrink(2.2);
            p.line_segment([b.left_top(), b.right_bottom()], s);
            p.line_segment([b.left_bottom(), b.right_top()], s);
        }
        VegasIcon::Lock => {
            let body = Rect::from_min_max(
                Pos2::new(r.left() + w * 0.16, c.y - 0.5),
                Pos2::new(r.right() - w * 0.16, r.bottom() - 0.5),
            );
            p.rect_filled(body, 1.0, col);
            let shackle = Rect::from_min_max(
                Pos2::new(r.left() + w * 0.28, r.top() + 0.6),
                Pos2::new(r.right() - w * 0.28, c.y + 0.8),
            );
            p.rect_stroke(shackle, 2.2, thin, egui::StrokeKind::Inside);
        }
        VegasIcon::DotsVert => {
            let rad = (w.min(h) * 0.13).clamp(1.0, 1.8);
            p.circle_filled(Pos2::new(c.x, r.top() + h * 0.22), rad, col);
            p.circle_filled(c, rad, col);
            p.circle_filled(Pos2::new(c.x, r.bottom() - h * 0.22), rad, col);
        }
    }
}
