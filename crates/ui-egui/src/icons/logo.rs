//! Regas's logo, drawn as crisp vector shapes matching `assets/icon_256.png`:
//! a Rust-orange 16-tooth gear wheel with 5 dark rivets, a dark slate inner
//! disc, and a bold white geometric "R" with a subtle Rust-orange rim accent.
//! Sharp at any size, with zero font dependency.

use std::f32::consts::{FRAC_PI_2, TAU};

use crate::egui::{Color32, Mesh, Painter, Pos2, Rect, Shape, Stroke, Vec2, pos2, vec2};

use super::path;

/// Logical coordinate grid of the emblem (`0..=SPAN`).
const SPAN: f32 = 100.0;
/// Under this many pixels across, nothing is drawn.
const LEAST_PIXELS: f32 = 4.0;
/// How far the corner of a soft edge may reach where the outline turns back
/// sharply, as a share of the bend.
const LEAST_BEND: f32 = 0.35;

/// Deep cobalt gear outer outline (`#001452`).
const GEAR_BORDER: Color32 = Color32::from_rgb(0x00, 0x14, 0x52);
/// Vibrant VEGAS electric-blue gear fill (`#064EFF`).
const GEAR_ORANGE: Color32 = Color32::from_rgb(0x06, 0x4E, 0xFF);
/// Dark slate inner disc bevel (`#2A3E62`).
const DISC_BEVEL: Color32 = Color32::from_rgb(0x2A, 0x3E, 0x62);
/// Deep dark slate center fill (`#0E1524`).
const DISC_FILL: Color32 = Color32::from_rgb(0x0E, 0x15, 0x24);
/// Rivet hole fill (`#0C121E`).
const RIVET_FILL: Color32 = Color32::from_rgb(0x0C, 0x12, 0x1E);
/// Subtle electric-blue offset rim behind the white "R".
const R_ACCENT: Color32 = Color32::from_rgb(0x16, 0x76, 0xFF);
/// Crisp bright white foreground "R" emblem.
const EMBLEM_COLOR: Color32 = Color32::from_rgb(0xFA, 0xFC, 0xFF);

/// Generates a closed clockwise polygon for a gear wheel centered at `(50, 50)`.
fn gear_polygon(r_root: f32, r_tip: f32, n_teeth: usize, tooth_base: f32, tooth_tip: f32) -> Vec<Pos2> {
    let mut pts = Vec::with_capacity(n_teeth * 4);
    let step = TAU / n_teeth as f32;
    let half_base = step * tooth_base * 0.5;
    let half_tip = step * tooth_tip * 0.5;
    for i in 0..n_teeth {
        let a0 = -FRAC_PI_2 + i as f32 * step;
        for (a, r) in [
            (a0 - half_base, r_root),
            (a0 - half_tip, r_tip),
            (a0 + half_tip, r_tip),
            (a0 + half_base, r_root),
        ] {
            pts.push(pos2(50.0 + r * a.cos(), 50.0 + r * a.sin()));
        }
    }
    pts
}

/// Builds the two hole-free polygons (vertical stem, and curved bowl + diagonal
/// leg) of the bold geometric "R" shifted by `(dx, dy)`, in `0..=100` units.
fn r_emblem_polygons(dx: f32, dy: f32) -> [Vec<Pos2>; 2] {
    let pt = |x: f32, y: f32| pos2(x + dx, y + dy);

    let stem = vec![
        pt(33.5, 29.0),
        pt(43.5, 29.0),
        pt(43.5, 71.5),
        pt(33.5, 71.5),
    ];

    let mut bowl_leg = Vec::with_capacity(34);
    bowl_leg.push(pt(42.5, 29.0));
    bowl_leg.push(pt(53.0, 29.0));

    let outer_steps = 14usize;
    let outer_start = -FRAC_PI_2;
    let outer_end = 1.22_f32;
    for i in 1..=outer_steps {
        let t = i as f32 / outer_steps as f32;
        let a = outer_start + (outer_end - outer_start) * t;
        bowl_leg.push(pt(53.0 + 14.5 * a.cos(), 42.5 + 13.5 * a.sin()));
    }

    bowl_leg.push(pt(69.5, 71.5));
    bowl_leg.push(pt(58.0, 71.5));
    bowl_leg.push(pt(46.0, 54.5));

    bowl_leg.push(pt(42.5, 54.5));
    bowl_leg.push(pt(42.5, 47.0));
    bowl_leg.push(pt(52.5, 47.0));

    let inner_steps = 10usize;
    for i in 1..=inner_steps {
        let t = i as f32 / inner_steps as f32;
        let a = FRAC_PI_2 - std::f32::consts::PI * t;
        bowl_leg.push(pt(52.5 + 4.8 * a.cos(), 42.5 + 4.5 * a.sin()));
    }

    bowl_leg.push(pt(42.5, 38.0));

    [stem, bowl_leg]
}

/// Draws the Regas logo inside `rect` (the square that fits it, centered), in
/// its Rust-gear + VEGAS-style "R" palette regardless of the active UI theme.
pub fn paint(painter: &Painter, rect: Rect) {
    let s = rect.width().min(rect.height());
    let ppp = painter.ctx().pixels_per_point();
    if !(s * ppp).is_finite() || s * ppp < LEAST_PIXELS {
        return;
    }
    let unit = s / SPAN;
    let snap = |v: f32| (v * ppp).round() / ppp;
    let corner = rect.center() - vec2(s, s) / 2.0;
    let corner = pos2(snap(corner.x), snap(corner.y));
    let to_px = |p: Pos2| corner + vec2(p.x * unit, p.y * unit);
    let center = to_px(pos2(50.0, 50.0));

    // Fewer teeth at tiny icon sizes so the cog reads crisply without aliasing.
    let n_teeth = if s * ppp >= 28.0 { 16 } else { 12 };

    // 1. Dark rust gear outline + vibrant Rust-orange gear fill.
    let outer_gear: Vec<Pos2> = gear_polygon(40.5, 48.0, n_teeth, 0.52, 0.28)
        .into_iter()
        .map(to_px)
        .collect();
    smooth_fill(painter, &outer_gear, GEAR_BORDER);

    let inner_gear: Vec<Pos2> = gear_polygon(39.0, 46.2, n_teeth, 0.45, 0.22)
        .into_iter()
        .map(to_px)
        .collect();
    smooth_fill(painter, &inner_gear, GEAR_ORANGE);

    // 2. Five dark rivet dots around the orange gear ring (when big enough to read).
    if s * ppp >= 24.0 {
        let r_ring = 35.5 * unit;
        let r_dot = (1.9 * unit).max(0.9);
        for i in 0..5 {
            let ang = -FRAC_PI_2 + i as f32 * (TAU / 5.0);
            let p = center + vec2(r_ring * ang.cos(), r_ring * ang.sin());
            painter.circle_filled(p, r_dot, RIVET_FILL);
        }
    }

    // 3. Dark slate center disc with metallic bevel rim.
    painter.circle_filled(center, 32.0 * unit, DISC_BEVEL);
    painter.circle_filled(center, 29.8 * unit, DISC_FILL);

    // 4. Subtle orange offset rim + bold white geometric "R".
    for (dx, dy, color) in [(-0.8, 0.8, R_ACCENT), (0.0, 0.0, EMBLEM_COLOR)] {
        for poly in r_emblem_polygons(dx, dy) {
            let pts: Vec<Pos2> = poly.into_iter().map(to_px).collect();
            smooth_fill(painter, &pts, color);
        }
    }
}

/// Fills a polygon (concave ones too) so that its outline is where the color
/// is half there: whole half a pixel inside it and gone half a pixel outside,
/// which is what the coverage of a rasterizer gives it.
fn smooth_fill(painter: &Painter, points: &[Pos2], color: Color32) {
    let n = points.len();
    if n < 3 {
        return;
    }
    let winding: f32 = (0..n)
        .map(|i| {
            let (a, b) = (points[i], points[(i + 1) % n]);
            a.x * b.y - b.x * a.y
        })
        .sum();
    let sign = if winding > 0.0 { -1.0 } else { 1.0 };
    let normal = |i: usize| {
        let d = points[(i + 1) % n] - points[i];
        let l = d.length();
        if l < 1e-6 {
            Vec2::ZERO
        } else {
            vec2(d.y * sign / l, -d.x * sign / l)
        }
    };
    let half = 0.5 / painter.ctx().pixels_per_point();
    let offset = |i: usize| {
        let (a, b) = (normal((i + n - 1) % n), normal(i));
        let sum = a + b;
        let denom = sum.length_sq();
        if denom < 1e-6 {
            b * half
        } else {
            let reach = (2.0 / denom).sqrt().min(1.0 / LEAST_BEND);
            sum * (half * reach / denom.sqrt())
        }
    };
    let mut inner = Vec::with_capacity(n);
    let mut outer = Vec::with_capacity(n);
    for i in 0..n {
        let o = offset(i);
        inner.push(points[i] - o);
        outer.push(points[i] + o);
    }
    let triangles = path::triangulate(&inner);
    if triangles.is_empty() {
        painter.add(Shape::convex_polygon(
            points.to_vec(),
            color,
            Stroke::NONE,
        ));
        return;
    }
    let mut mesh = Mesh::default();
    let clear = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 0);
    for &p in &inner {
        mesh.colored_vertex(p, color);
    }
    for &p in &outer {
        mesh.colored_vertex(p, clear);
    }
    mesh.indices.extend(triangles);
    let n = n as u32;
    for i in 0..n {
        let j = (i + 1) % n;
        mesh.add_triangle(i, j, n + j);
        mesh.add_triangle(i, n + j, n + i);
    }
    painter.add(Shape::mesh(mesh));
}
