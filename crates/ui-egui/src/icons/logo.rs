//! Regas's logo, drawn as crisp vector shapes in its own electric-blue
//! palette matching `assets/icon_256.png`: a dark navy-slate rounded tile
//! with an electric-blue border, two ghosted frame-blended cyan "R" trails,
//! and a bright white-cyan geometric "R" emblem on top. Sharp at any size,
//! with zero font dependency.

use std::f32::consts::FRAC_PI_2;

use crate::egui::{Color32, Mesh, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, pos2, vec2};

use super::path;

/// Logical coordinate grid of the emblem (`0..=SPAN`).
const SPAN: f32 = 100.0;
/// Under this many pixels across, nothing is drawn.
const LEAST_PIXELS: f32 = 4.0;
/// How far the corner of a soft edge may reach where the outline turns back
/// sharply, as a share of the bend.
const LEAST_BEND: f32 = 0.35;

/// Dark navy-slate rounded square background (`#0E1B2E`).
const BG_FILL: Color32 = Color32::from_rgb(0x0E, 0x1B, 0x2E);
/// Subtle electric-blue border (`#1A8CFF`).
const BORDER_BLUE: Color32 = Color32::from_rgb(0x1A, 0x8C, 0xFF);
/// Outer motion-blur cyan trail (`rgba(30, 165, 255, 70)`).
fn trail_far() -> Color32 {
    Color32::from_rgba_unmultiplied(30, 165, 255, 70)
}
/// Inner motion-blur cyan trail (`rgba(60, 200, 255, 130)`).
fn trail_near() -> Color32 {
    Color32::from_rgba_unmultiplied(60, 200, 255, 130)
}
/// Crisp bright white-cyan foreground "R" emblem.
const EMBLEM_COLOR: Color32 = Color32::from_rgb(0xE8, 0xF8, 0xFF);

/// Horizontal shifts (in `0..=100` grid units) for the ghosted trails.
const TRAIL_FAR_DX: f32 = -9.0;
const TRAIL_NEAR_DX: f32 = -4.5;

/// Builds the two hole-free polygons (vertical stem, and curved bowl + diagonal
/// leg) of the geometric "R" shifted horizontally by `dx`, in `0..=100` units.
fn r_emblem_polygons(dx: f32) -> [Vec<Pos2>; 2] {
    let pt = |x: f32, y: f32| pos2(x + dx, y);

    // 1. Vertical stem of the "R".
    let stem = vec![
        pt(34.0, 26.0),
        pt(47.5, 26.0),
        pt(47.5, 74.0),
        pt(34.0, 74.0),
    ];

    // 2. Curved upper bowl + diagonal leg as one hole-free clockwise polygon
    //    (its seam with the stem at x = 46.5..47.5 sits inside the opaque
    //    foreground stem, keeping the counter open so the cyan trails show
    //    through cleanly).
    let mut bowl_leg = Vec::with_capacity(34);
    bowl_leg.push(pt(46.5, 26.0));
    bowl_leg.push(pt(56.0, 26.0));

    // Outer bowl arc from -90° to +70°.
    let outer_steps = 14usize;
    let outer_start = -FRAC_PI_2;
    let outer_end = 1.22_f32;
    for i in 1..=outer_steps {
        let t = i as f32 / outer_steps as f32;
        let a = outer_start + (outer_end - outer_start) * t;
        bowl_leg.push(pt(56.0 + 16.0 * a.cos(), 41.0 + 15.0 * a.sin()));
    }

    // Diagonal leg.
    bowl_leg.push(pt(74.0, 74.0));
    bowl_leg.push(pt(59.0, 74.0));
    bowl_leg.push(pt(46.5, 56.0));

    // Return up the stem edge into the bowl counter.
    bowl_leg.push(pt(46.5, 45.8));
    bowl_leg.push(pt(55.0, 45.8));

    // Inner counter arc from +90° back to -90°.
    let inner_steps = 10usize;
    for i in 1..=inner_steps {
        let t = i as f32 / inner_steps as f32;
        let a = FRAC_PI_2 - std::f32::consts::PI * t;
        bowl_leg.push(pt(55.0 + 4.8 * a.cos(), 41.0 + 4.8 * a.sin()));
    }

    bowl_leg.push(pt(46.5, 36.2));

    [stem, bowl_leg]
}

/// Draws the Regas logo inside `rect` (the square that fits it, centered), in
/// its own electric-blue palette regardless of the active UI theme.
pub fn paint(painter: &Painter, rect: Rect) {
    let s = rect.width().min(rect.height());
    let ppp = painter.ctx().pixels_per_point();
    if !(s * ppp).is_finite() || s * ppp < LEAST_PIXELS {
        return;
    }
    let unit = s / SPAN;
    // The square's corner on a whole pixel, as the icons' is.
    let snap = |v: f32| (v * ppp).round() / ppp;
    let corner = rect.center() - vec2(s, s) / 2.0;
    let corner = pos2(snap(corner.x), snap(corner.y));
    let tile = Rect::from_min_size(corner, vec2(s, s));

    // Rounded dark navy-slate tile with subtle electric-blue inner border.
    painter.rect_filled(tile, s * 0.22, BG_FILL);
    let inset = (s * 0.045).max(1.0);
    let border_rect = tile.shrink(inset);
    if border_rect.is_positive() {
        let stroke_w = (s * 0.036).max(1.0);
        painter.rect_stroke(
            border_rect,
            (s * 0.175).max(1.0),
            Stroke::new(stroke_w, BORDER_BLUE),
            StrokeKind::Inside,
        );
    }

    // Two ghosted frame-blended cyan trails, then the crisp foreground "R".
    let to_px = |p: Pos2| corner + vec2(p.x * unit, p.y * unit);
    for (dx, color) in [
        (TRAIL_FAR_DX, trail_far()),
        (TRAIL_NEAR_DX, trail_near()),
        (0.0, EMBLEM_COLOR),
    ] {
        for poly in r_emblem_polygons(dx) {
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
    // The normal of the side from point `i` to the next, pointing out.
    let out = |i: usize| -> Vec2 {
        let along = (points[(i + 1) % n] - points[i]).normalized();
        let normal = vec2(along.y, -along.x);
        if winding >= 0.0 { normal } else { -normal }
    };
    // Half a pixel: the soft edge is a pixel wide, centered on the outline.
    let half = 0.5 / painter.ctx().pixels_per_point();
    let bends: Vec<Vec2> = (0..n)
        .map(|i| {
            let (before, after) = (out((i + n - 1) % n), out(i));
            // The corner of the edge, as far from both sides as the edge is
            // wide.
            (before + after) / (1.0 + before.dot(after)).max(LEAST_BEND)
        })
        .collect();
    let mut mesh = Mesh::default();
    for (&p, &bend) in points.iter().zip(&bends) {
        mesh.colored_vertex(p - bend * half, color);
    }
    for (&p, &bend) in points.iter().zip(&bends) {
        mesh.colored_vertex(p + bend * half, Color32::TRANSPARENT);
    }
    // The inside is the polygon's own triangles, moved in with its points.
    mesh.indices = path::triangulate(points);
    for i in 0..n {
        let j = (i + 1) % n;
        let (a, b, c, d) = (i as u32, j as u32, (n + i) as u32, (n + j) as u32);
        mesh.add_triangle(a, b, d);
        mesh.add_triangle(a, d, c);
    }
    painter.add(Shape::mesh(mesh));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_emblem_and_trails_stay_inside_the_tile() {
        let inside = 10.0_f32..=90.0_f32;
        for dx in [TRAIL_FAR_DX, TRAIL_NEAR_DX, 0.0] {
            for poly in r_emblem_polygons(dx) {
                assert!(poly.len() >= 4);
                for p in &poly {
                    assert!(
                        inside.contains(&p.x) && inside.contains(&p.y),
                        "a point outside the emblem margin (dx={dx}): {p:?}"
                    );
                }
                assert!(
                    !path::triangulate(&poly).is_empty(),
                    "emblem polygon failed to triangulate (dx={dx})"
                );
            }
        }
    }

    /// The logo draws at any size and scale: shapes with finite points in
    /// the Regas palette, and none at all where there is no room.
    #[test]
    fn the_logo_paints_at_any_size_and_scale() {
        use crate::egui::{Context, RawInput, epaint::Primitive};
        for ppp in [1.0, 1.5, 2.0] {
            let ctx = Context::default();
            ctx.set_pixels_per_point(ppp);
            for size in [3.0, 8.0, 14.0, 16.0, 20.0, 26.0, 33.0, 84.0, 200.0, 600.0] {
                let rect = Rect::from_min_size(pos2(10.3, 7.7), vec2(size, size));
                let mut out = ctx.run_ui(RawInput::default(), |ui| paint(ui.painter(), rect));
                out.textures_delta.clear();
                let painted = ctx.tessellate(out.shapes, ppp);
                assert_eq!(painted.is_empty(), size * ppp < LEAST_PIXELS, "{size} px");
                let mut colors = Vec::new();
                for primitive in painted {
                    let Primitive::Mesh(mesh) = primitive.primitive else {
                        continue;
                    };
                    assert!(mesh.vertices.iter().all(|v| v.pos.is_finite()));
                    assert!(
                        mesh.indices
                            .iter()
                            .all(|&i| (i as usize) < mesh.vertices.len())
                    );
                    colors.extend(mesh.vertices.iter().map(|v| v.color));
                }
                if size >= 84.0 {
                    for color in [
                        BG_FILL,
                        BORDER_BLUE,
                        trail_far(),
                        trail_near(),
                        EMBLEM_COLOR,
                    ] {
                        assert!(colors.contains(&color), "{size} px has no {color:?}");
                    }
                }
            }
        }
    }
}
