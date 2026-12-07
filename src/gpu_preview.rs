use crate::model::{ClipEvent, TransitionKind};
use eframe::egui;
use glow::HasContext;
use image::RgbaImage;
use std::sync::{Arc, Mutex, Weak};

const VERT_SRC: &str = r#"#version 330 core
out vec2 v_uv;
void main() {
    // Fullscreen CCW triangle covering [-1, 1] with zero VBO needed
    vec2 pos = vec2(
        (gl_VertexID == 1) ? 3.0 : -1.0,
        (gl_VertexID == 2) ? 3.0 : -1.0
    );
    v_uv = vec2((pos.x + 1.0) * 0.5, 1.0 - (pos.y + 1.0) * 0.5);
    gl_Position = vec4(pos, 0.0, 1.0);
}
"#;

const FRAG_SRC: &str = r#"#version 330 core
in vec2 v_uv;
out vec4 FragColor;

uniform sampler2D u_tex_a;
uniform sampler2D u_tex_b;
uniform sampler2D u_tex_overlay;

uniform int u_has_a;
uniform int u_has_b;
uniform int u_has_overlay;

uniform float u_zoom;
uniform vec2 u_pan;
uniform float u_rot_rad;
uniform float u_aspect;

uniform float u_brightness;
uniform float u_contrast;
uniform float u_saturation;
uniform float u_gamma;
uniform float u_hue_shift;
uniform float u_temperature;
uniform float u_grayscale;
uniform float u_invert;

uniform float u_sharpen;
uniform float u_blur_px;
uniform float u_vignette;
uniform float u_flash;
uniform float u_fade;
uniform float u_chroma;
uniform float u_mirror_x;
uniform float u_mirror_y;
uniform float u_pixelate;

uniform int u_glow_on;
uniform float u_glow_thresh;
uniform float u_glow_intensity;
uniform float u_glow_radius;

uniform vec2 u_texel;
uniform int u_bypass_fx;
uniform int u_split_compare;

uniform int u_trans_mode; // 0=none, 1=crossfade, 2=fade_black, 3=flash_white, 4=wipe_left, 5=wipe_right, 6=zoom_slide, 7=iris_circle, 8=diagonal_wipe, 9=zoom_blur
uniform float u_trans_frac;

vec2 transform_uv(vec2 uv) {
    vec2 muv = uv;
    if (u_mirror_x > 0.5) {
        muv.x = 1.0 - muv.x;
    }
    if (u_mirror_y > 0.5) {
        muv.y = 1.0 - muv.y;
    }
    float aspect = max(u_aspect, 0.001);
    vec2 p = muv - vec2(0.5);
    p.x *= aspect;
    float c = cos(u_rot_rad);
    float s = sin(u_rot_rad);
    p = vec2(p.x * c + p.y * s, -p.x * s + p.y * c);
    p /= max(u_zoom, 0.2);
    p.x /= aspect;
    p += vec2(0.5) - u_pan;
    return p;
}

// Clamps strictly to valid texel centers to eliminate sub-texel edge bleed
vec3 sample_clamped(sampler2D tex, vec2 uv) {
    vec2 half_texel = u_texel * 0.5;
    return texture(tex, clamp(uv, half_texel, vec2(1.0) - half_texel)).rgb;
}

// Quantizes UV to a resolution-consistent crisp mosaic block grid (2px..48px at 1080p)
vec2 quantize_uv(vec2 uv) {
    if (u_pixelate > 0.005) {
        float h_px = 1.0 / max(u_texel.y, 1e-5);
        float res_scale = max(h_px / 1080.0, 0.3);
        float block_px = max(mix(2.0, 48.0, clamp(u_pixelate, 0.0, 1.0)) * res_scale, 2.0);
        vec2 block_uv = u_texel * block_px;
        return (floor(uv / block_uv) + 0.5) * block_uv;
    }
    return uv;
}

// Samples RGB with optional pixelate quantization + radial chromatic aberration (R outward, B inward)
vec3 sample_rgb(sampler2D tex, vec2 uv, vec2 ca_off) {
    if (u_chroma > 0.005) {
        float r = sample_clamped(tex, quantize_uv(uv - ca_off)).r;
        float g = sample_clamped(tex, quantize_uv(uv)).g;
        float b = sample_clamped(tex, quantize_uv(uv + ca_off)).b;
        return vec3(r, g, b);
    }
    return sample_clamped(tex, quantize_uv(uv));
}

// Anti-aliased in-bounds coverage mask for transformed UVs:
// - Exact 1.0 across every pixel of an untransformed frame (zero dark border seam)
// - Exact 0.0 outside [0, 1] (clean black with zero stretched edge pixels)
// - Smooth sub-pixel anti-aliasing on rotated / zoomed-out / shaken edges
float in_bounds_mask(vec2 uv) {
    vec2 fw = max(fwidth(uv), vec2(1e-6));
    vec2 lo = smoothstep(-0.5 * fw, 0.5 * fw, uv);
    vec2 hi = smoothstep(-0.5 * fw, 0.5 * fw, vec2(1.0) - uv);
    return lo.x * lo.y * hi.x * hi.y;
}

// Core tone grade: brightness, contrast, NaN-safe gamma, saturation, hue shift, temperature, grayscale, invert
vec3 grade_tone(vec3 col) {
    col += vec3(u_brightness);
    col = (col - 0.5) * u_contrast + 0.5;
    col = clamp(col, vec3(0.0), vec3(1.0));
    if (abs(u_gamma - 1.0) > 0.005) {
        float inv_gamma = 1.0 / clamp(u_gamma, 0.2, 3.0);
        // Guard pow(0.0, y) against driver NaN while preserving exact black
        col = mix(vec3(0.0), pow(max(col, vec3(1e-6)), vec3(inv_gamma)), step(vec3(1e-6), col));
    }
    float luma = dot(col, vec3(0.2126, 0.7152, 0.0722));
    col = mix(vec3(luma), col, max(u_saturation, 0.0));
    col = clamp(col, vec3(0.0), vec3(1.0));
    if (abs(u_hue_shift) > 0.5) {
        float rad = radians(u_hue_shift);
        float c = cos(rad);
        float s = sin(rad);
        const vec3 k = vec3(0.57735027);
        col = col * c + cross(k, col) * s + k * dot(k, col) * (1.0 - c);
        col = clamp(col, vec3(0.0), vec3(1.0));
    }
    if (abs(u_temperature) > 0.005) {
        float t = clamp(u_temperature, -1.0, 1.0);
        col *= vec3(1.0 + t * 0.28, 1.0 + t * 0.05, 1.0 - t * 0.28);
        col = clamp(col, vec3(0.0), vec3(1.0));
    }
    if (u_grayscale > 0.005) {
        float gluma = dot(col, vec3(0.2126, 0.7152, 0.0722));
        col = mix(col, vec3(gluma), clamp(u_grayscale, 0.0, 1.0));
    }
    if (u_invert > 0.005) {
        col = mix(col, vec3(1.0) - col, clamp(u_invert, 0.0, 1.0));
    }
    return clamp(col, vec3(0.0), vec3(1.0));
}

// Strict bounded sample + tone grade for glow taps so bright borders never smear outside frame
vec3 sample_bounded_graded(sampler2D tex, vec2 uv, vec2 ca_off) {
    if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0) {
        return vec3(0.0);
    }
    return grade_tone(sample_rgb(tex, uv, ca_off));
}

vec3 apply_grade(vec3 col, vec2 uv) {
    col = grade_tone(col);

    if (u_vignette > 0.005) {
        vec2 d = (uv - 0.5) * 2.0;
        float dist = length(d) * 0.70710678;
        float v = clamp((dist - 0.35) / 0.75, 0.0, 1.0);
        float vm = clamp(1.0 - v * v * clamp(u_vignette, 0.0, 1.0), 0.0, 1.0);
        col *= vm;
    }
    if (u_flash > 0.005) {
        col = mix(col, vec3(1.0), clamp(u_flash, 0.0, 1.0));
    }
    return clamp(col, vec3(0.0), vec3(1.0));
}

vec3 sample_fx(sampler2D tex, vec2 uv, vec2 tuv, float bounds, bool do_fx) {
    if (!do_fx) {
        return sample_clamped(tex, uv);
    }
    if (bounds <= 0.0001) {
        return vec3(0.0);
    }

    vec2 ca_off = (u_chroma > 0.005) ? (uv - vec2(0.5)) * (u_chroma * 0.04) : vec2(0.0);
    vec3 col = sample_rgb(tex, tuv, ca_off);

    // GPU Blur (17-tap 2-ring weighted Gaussian kernel — smooth at high radius without ghosting)
    if (u_blur_px > 0.25) {
        vec2 o1 = u_texel * (u_blur_px * 0.5);
        vec2 o2 = u_texel * u_blur_px;
        vec3 acc = col * 0.16;
        acc += sample_rgb(tex, tuv + vec2( o1.x,   0.0), ca_off) * 0.09;
        acc += sample_rgb(tex, tuv + vec2(-o1.x,   0.0), ca_off) * 0.09;
        acc += sample_rgb(tex, tuv + vec2(  0.0,  o1.y), ca_off) * 0.09;
        acc += sample_rgb(tex, tuv + vec2(  0.0, -o1.y), ca_off) * 0.09;
        acc += sample_rgb(tex, tuv + vec2( o1.x,  o1.y), ca_off) * 0.05;
        acc += sample_rgb(tex, tuv + vec2(-o1.x,  o1.y), ca_off) * 0.05;
        acc += sample_rgb(tex, tuv + vec2( o1.x, -o1.y), ca_off) * 0.05;
        acc += sample_rgb(tex, tuv + vec2(-o1.x, -o1.y), ca_off) * 0.05;
        acc += sample_rgb(tex, tuv + vec2( o2.x,   0.0), ca_off) * 0.045;
        acc += sample_rgb(tex, tuv + vec2(-o2.x,   0.0), ca_off) * 0.045;
        acc += sample_rgb(tex, tuv + vec2(  0.0,  o2.y), ca_off) * 0.045;
        acc += sample_rgb(tex, tuv + vec2(  0.0, -o2.y), ca_off) * 0.045;
        acc += sample_rgb(tex, tuv + vec2( o2.x,  o2.y), ca_off) * 0.025;
        acc += sample_rgb(tex, tuv + vec2(-o2.x,  o2.y), ca_off) * 0.025;
        acc += sample_rgb(tex, tuv + vec2( o2.x, -o2.y), ca_off) * 0.025;
        acc += sample_rgb(tex, tuv + vec2(-o2.x, -o2.y), ca_off) * 0.025;
        col = acc;
    }

    // GPU Unsharp Mask / Sharpen (8-tap isotropic kernel)
    if (u_sharpen > 0.02) {
        vec2 o = u_texel * 1.25;
        vec3 blur =
            (sample_rgb(tex, tuv + vec2( o.x,  0.0), ca_off) +
             sample_rgb(tex, tuv + vec2(-o.x,  0.0), ca_off) +
             sample_rgb(tex, tuv + vec2( 0.0,  o.y), ca_off) +
             sample_rgb(tex, tuv + vec2( 0.0, -o.y), ca_off)) * 0.15 +
            (sample_rgb(tex, tuv + vec2( o.x,  o.y), ca_off) +
             sample_rgb(tex, tuv + vec2(-o.x,  o.y), ca_off) +
             sample_rgb(tex, tuv + vec2( o.x, -o.y), ca_off) +
             sample_rgb(tex, tuv + vec2(-o.x, -o.y), ca_off)) * 0.10;
        col = clamp(col + (col - blur) * u_sharpen, vec3(0.0), vec3(1.0));
    }

    col = apply_grade(col, uv);

    // GPU VEGAS Glow / Bloom (17-tap staggered 2-ring bright-pass radial bloom + screen blend)
    if (u_glow_on == 1 && u_glow_intensity > 0.01) {
        float thresh = clamp(u_glow_thresh, 0.0, 0.98);
        float inv_span = 1.0 / max(1.0 - thresh, 0.02);

        float l0 = dot(col, vec3(0.2126, 0.7152, 0.0722));
        float k0 = clamp((l0 - thresh) * inv_span, 0.0, 1.0);
        vec3 bloom = col * k0 * 0.12;

        float r1 = max(u_glow_radius * 0.50, 1.25);
        float r2 = max(u_glow_radius * 1.10, 2.75);
        const float PI2 = 6.2831853;
        const float HALF_STEP = PI2 / 16.0;
        for (int i = 0; i < 8; i++) {
            float a1 = float(i) * (PI2 / 8.0);
            float a2 = a1 + HALF_STEP;
            vec2 o1 = vec2(cos(a1), sin(a1)) * u_texel * r1;
            vec2 o2 = vec2(cos(a2), sin(a2)) * u_texel * r2;
            vec3 s1 = sample_bounded_graded(tex, tuv + o1, ca_off);
            vec3 s2 = sample_bounded_graded(tex, tuv + o2, ca_off);
            float l1 = dot(s1, vec3(0.2126, 0.7152, 0.0722));
            float l2 = dot(s2, vec3(0.2126, 0.7152, 0.0722));
            float k1 = clamp((l1 - thresh) * inv_span, 0.0, 1.0);
            float k2 = clamp((l2 - thresh) * inv_span, 0.0, 1.0);
            bloom += s1 * k1 * 0.075 + s2 * k2 * 0.035;
        }
        vec3 g = clamp(bloom * u_glow_intensity * 1.25, vec3(0.0), vec3(1.0));
        col = vec3(1.0) - (vec3(1.0) - col) * (vec3(1.0) - g);
    }

    return col * bounds;
}

// Fast FX tap for multi-tap radial ZoomBlur transition (derivative-free for uniform control flow)
vec3 sample_fx_tap(sampler2D tex, vec2 uv_screen, bool do_fx) {
    if (!do_fx) {
        return sample_clamped(tex, uv_screen);
    }
    vec2 p = transform_uv(uv_screen);
    if (p.x < 0.0 || p.x > 1.0 || p.y < 0.0 || p.y > 1.0) {
        return vec3(0.0);
    }
    vec2 ca_off = (u_chroma > 0.005) ? (uv_screen - vec2(0.5)) * (u_chroma * 0.04) : vec2(0.0);
    vec3 col = sample_rgb(tex, p, ca_off);
    return apply_grade(col, uv_screen);
}

void main() {
    // Evaluate derivatives in uniform control flow before any per-fragment branching
    vec2 tuv = transform_uv(v_uv);
    float bounds = in_bounds_mask(tuv);
    float split_fw = max(fwidth(v_uv.x), u_texel.x);

    vec3 col = vec3(0.0);
    bool split_left = (u_split_compare == 1) && (v_uv.x < 0.5);
    bool do_fx = (u_bypass_fx == 0) && !split_left;

    if (u_has_a == 1) {
        if (u_has_b == 1 && u_trans_mode > 0) {
            float f = clamp(u_trans_frac, 0.0, 1.0);
            if (u_trans_mode == 6) {
                // Smooth eased horizontal Push / ZoomSlide
                float e = smoothstep(0.0, 1.0, f);
                vec2 uv_a = vec2(v_uv.x + e, v_uv.y);
                vec2 uv_b = vec2(v_uv.x - (1.0 - e), v_uv.y);
                vec2 tuv_a = transform_uv(uv_a);
                vec2 tuv_b = transform_uv(uv_b);
                float bounds_a = in_bounds_mask(tuv_a);
                float bounds_b = in_bounds_mask(tuv_b);
                col = (v_uv.x < (1.0 - e))
                    ? sample_fx(u_tex_a, uv_a, tuv_a, bounds_a, do_fx)
                    : sample_fx(u_tex_b, uv_b, tuv_b, bounds_b, do_fx);
            } else if (u_trans_mode == 9) {
                // Dynamic radial zoom-in / zoom-out crossfade blur
                float peak = sin(f * 3.14159265);
                if (peak <= 0.002) {
                    col = (f < 0.5)
                        ? sample_fx(u_tex_a, v_uv, tuv, bounds, do_fx)
                        : sample_fx(u_tex_b, v_uv, tuv, bounds, do_fx);
                } else {
                    float scale_a = 1.0 + f * f * 0.55;
                    float inv_f = 1.0 - f;
                    float scale_b = 1.0 + inv_f * inv_f * 0.55;
                    vec2 centered = v_uv - vec2(0.5);
                    vec3 acc_a = vec3(0.0);
                    vec3 acc_b = vec3(0.0);
                    for (int i = 0; i < 7; i++) {
                        float k = (float(i) / 6.0 - 0.5) * peak * 0.16;
                        vec2 uv_ai = centered / (scale_a * (1.0 + k)) + vec2(0.5);
                        vec2 uv_bi = centered / (scale_b * (1.0 - k)) + vec2(0.5);
                        acc_a += sample_fx_tap(u_tex_a, uv_ai, do_fx);
                        acc_b += sample_fx_tap(u_tex_b, uv_bi, do_fx);
                    }
                    float blend = smoothstep(0.1, 0.9, f);
                    col = mix(acc_a / 7.0, acc_b / 7.0, blend);
                }
            } else {
                vec3 ca = sample_fx(u_tex_a, v_uv, tuv, bounds, do_fx);
                vec3 cb = sample_fx(u_tex_b, v_uv, tuv, bounds, do_fx);
                if (u_trans_mode == 2) {
                    col = (f < 0.5) ? mix(ca, vec3(0.0), f * 2.0) : mix(vec3(0.0), cb, (f - 0.5) * 2.0);
                } else if (u_trans_mode == 3) {
                    col = (f < 0.5) ? mix(ca, vec3(1.0), f * 2.0) : mix(vec3(1.0), cb, (f - 0.5) * 2.0);
                } else if (u_trans_mode == 4) {
                    col = (v_uv.x >= (1.0 - f)) ? cb : ca;
                } else if (u_trans_mode == 5) {
                    col = (v_uv.x <= f) ? cb : ca;
                } else if (u_trans_mode == 7) {
                    // Aspect-corrected smooth radial circular iris reveal from center
                    float aspect = max(u_aspect, 0.001);
                    vec2 d = v_uv - vec2(0.5);
                    d.x *= aspect;
                    float dist = length(d);
                    float max_r = length(vec2(0.5 * aspect, 0.5));
                    float feather = 0.03 * max_r;
                    float radius = f * (max_r + feather * 2.0) - feather;
                    float mask = 1.0 - smoothstep(radius - feather, radius + feather, dist);
                    col = mix(ca, cb, mask);
                } else if (u_trans_mode == 8) {
                    // Smooth feathered 45-degree diagonal wipe
                    float diag = (v_uv.x + v_uv.y) * 0.5;
                    float feather = 0.06;
                    float edge = f * (1.0 + feather * 2.0) - feather;
                    float mask = 1.0 - smoothstep(edge - feather, edge + feather, diag);
                    col = mix(ca, cb, mask);
                } else {
                    col = mix(ca, cb, f);
                }
            }
        } else {
            col = sample_fx(u_tex_a, v_uv, tuv, bounds, do_fx);
        }
    }

    col *= clamp(u_fade, 0.0, 1.0);

    // Split-screen cyan divider line
    if (u_split_compare == 1 && abs(v_uv.x - 0.5) < split_fw * 1.25) {
        col = vec3(0.0, 0.72, 1.0);
    }

    // Alpha-composite straight-alpha Text Generator / Solid overlay on GPU
    if (u_has_overlay == 1) {
        vec4 ov = texture(u_tex_overlay, clamp(v_uv, vec2(0.0), vec2(1.0)));
        col = mix(col, ov.rgb, clamp(ov.a, 0.0, 1.0));
    }

    // Subtle sub-LSB triangular dither on non-extremal pixels to prevent 8-bit gradient banding
    vec2 seed = gl_FragCoord.xy;
    float n1 = fract(sin(dot(seed, vec2(12.9898, 78.233))) * 43758.5453);
    float n2 = fract(sin(dot(seed + vec2(1.0, 1.0), vec2(12.9898, 78.233))) * 43758.5453);
    float dither = (n1 + n2 - 1.0) / 255.0;
    vec3 mid_mask = step(vec3(0.002), col) * step(col, vec3(0.998));
    col = clamp(col + dither * mid_mask, vec3(0.0), vec3(1.0));

    FragColor = vec4(col, 1.0);
}
"#;

#[inline]
fn sanitize(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

#[derive(Debug, Clone)]
pub struct GpuShaderParams {
    pub zoom: f32,
    pub pan_x: f32,
    pub pan_y: f32,
    pub rot_rad: f32,
    pub aspect: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub gamma: f32,
    pub hue_shift: f32,
    pub temperature: f32,
    pub grayscale: f32,
    pub invert: f32,
    pub sharpen: f32,
    pub blur_px: f32,
    pub vignette: f32,
    pub flash: f32,
    pub fade: f32,
    pub chroma_aberration: f32,
    pub mirror_x: f32,
    pub mirror_y: f32,
    pub pixelate: f32,
    pub glow_on: bool,
    pub glow_thresh: f32,
    pub glow_intensity: f32,
    pub glow_radius: f32,
    pub bypass_fx: bool,
    pub split_compare: bool,
    pub trans_mode: i32,
    pub trans_frac: f32,
}

impl Default for GpuShaderParams {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
            rot_rad: 0.0,
            aspect: 16.0 / 9.0,
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            gamma: 1.0,
            hue_shift: 0.0,
            temperature: 0.0,
            grayscale: 0.0,
            invert: 0.0,
            sharpen: 0.0,
            blur_px: 0.0,
            vignette: 0.0,
            flash: 0.0,
            fade: 1.0,
            chroma_aberration: 0.0,
            mirror_x: 0.0,
            mirror_y: 0.0,
            pixelate: 0.0,
            glow_on: false,
            glow_thresh: 0.65,
            glow_intensity: 0.45,
            glow_radius: 10.0,
            bypass_fx: false,
            split_compare: false,
            trans_mode: 0,
            trans_frac: 0.0,
        }
    }
}

impl GpuShaderParams {
    pub fn from_clip(
        clip: &ClipEvent,
        local_t: f64,
        fade: f32,
        aspect: f32,
        bypass_fx: bool,
        split_compare: bool,
    ) -> Self {
        let fx = &clip.fx;
        let safe_t = local_t.max(0.0);
        let t_norm = (local_t / clip.duration_sec.max(0.01)).clamp(0.0, 1.0) as f32;
        let (pc_zoom, pc_pan_x, pc_pan_y, pc_rot_deg) = clip.pan_crop.eval(t_norm);

        // Compute damped procedural beat shake uniforms on CPU (zero pixel cost)
        let (sh_x, sh_y, sh_rot, sh_zoom) = if fx.enabled && fx.shake_intensity > 0.005 {
            let t = safe_t as f32;
            let decay = (-t * 4.5).exp().max(0.15);
            let amp = sanitize(fx.shake_intensity, 0.0).clamp(0.0, 2.0) * decay;
            let f = sanitize(fx.shake_freq, 18.0).clamp(0.5, 60.0);
            (
                (t * f * 6.283_185_5).sin() * amp * 0.035,
                (t * f * 7.917 + 1.3).cos() * amp * 0.035,
                (t * f * 5.13 + 0.7).sin() * amp * 2.8,
                1.0 + amp * 0.08,
            )
        } else {
            (0.0, 0.0, 0.0, 1.0)
        };

        let flash_dur = sanitize(fx.flash_in_sec, 0.0).max(0.0);
        let flash = if fx.enabled && flash_dur > 0.005 && local_t >= 0.0 && local_t < flash_dur as f64
        {
            ((1.0 - (local_t / flash_dur as f64) as f32).clamp(0.0, 1.0)).powf(1.8) * 0.85
        } else {
            0.0
        };

        let zoom = (sanitize(pc_zoom, 1.0) * sh_zoom).clamp(0.2, 10.0);
        let pan_x = sanitize(pc_pan_x, 0.0) + sh_x;
        let pan_y = sanitize(pc_pan_y, 0.0) + sh_y;
        let rot_rad = (sanitize(pc_rot_deg, 0.0) + sh_rot).to_radians();

        Self {
            zoom,
            pan_x,
            pan_y,
            rot_rad,
            aspect: sanitize(aspect, 16.0 / 9.0).clamp(0.1, 10.0),
            brightness: if fx.enabled {
                sanitize(fx.brightness, 0.0).clamp(-1.0, 1.0)
            } else {
                0.0
            },
            contrast: if fx.enabled {
                sanitize(fx.contrast, 1.0).clamp(0.0, 4.0)
            } else {
                1.0
            },
            saturation: if fx.enabled {
                sanitize(fx.saturation, 1.0).clamp(0.0, 4.0)
            } else {
                1.0
            },
            gamma: if fx.enabled {
                sanitize(fx.gamma, 1.0).clamp(0.2, 3.0)
            } else {
                1.0
            },
            hue_shift: if fx.enabled {
                sanitize(fx.hue_shift, 0.0).clamp(-180.0, 180.0)
            } else {
                0.0
            },
            temperature: if fx.enabled {
                sanitize(fx.temperature, 0.0).clamp(-1.0, 1.0)
            } else {
                0.0
            },
            grayscale: if fx.enabled {
                sanitize(fx.grayscale, 0.0).clamp(0.0, 1.0)
            } else {
                0.0
            },
            invert: if fx.enabled && fx.invert { 1.0 } else { 0.0 },
            sharpen: if fx.enabled {
                sanitize(fx.sharpen, 0.0).clamp(0.0, 3.0)
            } else {
                0.0
            },
            blur_px: if fx.enabled {
                sanitize(fx.blur_radius, 0.0).clamp(0.0, 32.0)
            } else {
                0.0
            },
            vignette: if fx.enabled {
                sanitize(fx.vignette, 0.0).clamp(0.0, 1.0)
            } else {
                0.0
            },
            flash: flash.clamp(0.0, 1.0),
            fade: sanitize(fade, 1.0).clamp(0.0, 1.0),
            chroma_aberration: if fx.enabled {
                sanitize(fx.chroma_aberration, 0.0).clamp(0.0, 1.0)
            } else {
                0.0
            },
            mirror_x: if fx.enabled && fx.mirror_x { 1.0 } else { 0.0 },
            mirror_y: if fx.enabled && fx.mirror_y { 1.0 } else { 0.0 },
            pixelate: if fx.enabled {
                sanitize(fx.pixelate, 0.0).clamp(0.0, 1.0)
            } else {
                0.0
            },
            glow_on: fx.enabled && fx.glow_enabled,
            glow_thresh: sanitize(fx.glow_threshold, 0.65).clamp(0.0, 0.98),
            glow_intensity: sanitize(fx.glow_intensity, 0.45).clamp(0.0, 3.0),
            glow_radius: sanitize(fx.glow_radius, 10.0).clamp(0.0, 64.0),
            bypass_fx,
            split_compare,
            trans_mode: 0,
            trans_frac: 0.0,
        }
    }

    pub fn set_transition(&mut self, kind: TransitionKind, frac: f32) {
        self.trans_mode = match kind {
            TransitionKind::Crossfade => 1,
            TransitionKind::FadeBlack => 2,
            TransitionKind::FlashWhite => 3,
            TransitionKind::WipeLeft => 4,
            TransitionKind::WipeRight => 5,
            TransitionKind::ZoomSlide => 6,
            TransitionKind::IrisCircle => 7,
            TransitionKind::DiagonalWipe => 8,
            TransitionKind::ZoomBlur => 9,
        };
        self.trans_frac = sanitize(frac, 0.0).clamp(0.0, 1.0);
    }
}

struct GlTextureSlot {
    tex: glow::Texture,
    w: u32,
    h: u32,
    last_ref: Option<Weak<RgbaImage>>,
}

pub struct GpuPreviewState {
    program: glow::Program,
    vao: glow::VertexArray,
    slot_a: GlTextureSlot,
    slot_b: GlTextureSlot,
    slot_ov: GlTextureSlot,
    destroyed: bool,
    // Pending frames to upload on the GL thread
    pub frame_a: Option<Arc<RgbaImage>>,
    pub frame_b: Option<Arc<RgbaImage>>,
    pub frame_ov: Option<Arc<RgbaImage>>,
    pub params: GpuShaderParams,
}

impl GpuPreviewState {
    pub fn new(gl: &glow::Context) -> Result<Self, String> {
        unsafe {
            let program = compile_program(gl, VERT_SRC, FRAG_SRC)?;
            let vao = match gl.create_vertex_array() {
                Ok(v) => v,
                Err(e) => {
                    gl.delete_program(program);
                    return Err(e);
                }
            };
            let slot_a = match create_tex_slot(gl) {
                Ok(s) => s,
                Err(e) => {
                    gl.delete_vertex_array(vao);
                    gl.delete_program(program);
                    return Err(e);
                }
            };
            let slot_b = match create_tex_slot(gl) {
                Ok(s) => s,
                Err(e) => {
                    gl.delete_texture(slot_a.tex);
                    gl.delete_vertex_array(vao);
                    gl.delete_program(program);
                    return Err(e);
                }
            };
            let slot_ov = match create_tex_slot(gl) {
                Ok(s) => s,
                Err(e) => {
                    gl.delete_texture(slot_b.tex);
                    gl.delete_texture(slot_a.tex);
                    gl.delete_vertex_array(vao);
                    gl.delete_program(program);
                    return Err(e);
                }
            };
            Ok(Self {
                program,
                vao,
                slot_a,
                slot_b,
                slot_ov,
                destroyed: false,
                frame_a: None,
                frame_b: None,
                frame_ov: None,
                params: GpuShaderParams::default(),
            })
        }
    }

    /// Releases all OpenGL objects owned by this preview state (safe to call on app shutdown).
    #[allow(dead_code)]
    pub fn destroy(&mut self, gl: &glow::Context) {
        if self.destroyed {
            return;
        }
        self.destroyed = true;
        self.frame_a = None;
        self.frame_b = None;
        self.frame_ov = None;
        self.slot_a.last_ref = None;
        self.slot_b.last_ref = None;
        self.slot_ov.last_ref = None;
        unsafe {
            gl.delete_texture(self.slot_a.tex);
            gl.delete_texture(self.slot_b.tex);
            gl.delete_texture(self.slot_ov.tex);
            gl.delete_vertex_array(self.vao);
            gl.delete_program(self.program);
        }
    }

    pub fn paint(&mut self, gl: &glow::Context) {
        if self.destroyed {
            return;
        }
        unsafe {
            let has_a = if let Some(ref img) = self.frame_a {
                i32::from(upload_slot(gl, &mut self.slot_a, img))
            } else {
                self.slot_a.last_ref = None;
                0
            };
            let has_b = if let Some(ref img) = self.frame_b {
                i32::from(upload_slot(gl, &mut self.slot_b, img))
            } else {
                self.slot_b.last_ref = None;
                0
            };
            let has_ov = if let Some(ref img) = self.frame_ov {
                i32::from(upload_slot(gl, &mut self.slot_ov, img))
            } else {
                self.slot_ov.last_ref = None;
                0
            };

            let w = self.slot_a.w.max(1) as f32;
            let h = self.slot_a.h.max(1) as f32;
            let res_scale = (h / 1080.0).max(0.3);

            gl.use_program(Some(self.program));
            gl.bind_vertex_array(Some(self.vao));

            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.slot_a.tex));
            set_i32(gl, self.program, "u_tex_a", 0);

            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.slot_b.tex));
            set_i32(gl, self.program, "u_tex_b", 1);

            gl.active_texture(glow::TEXTURE2);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.slot_ov.tex));
            set_i32(gl, self.program, "u_tex_overlay", 2);

            let p = &self.params;
            let scaled_blur = if p.blur_px > 0.25 {
                (p.blur_px * res_scale).max(0.5)
            } else {
                0.0
            };
            let scaled_glow_r = (p.glow_radius * res_scale).max(1.0);

            set_i32(gl, self.program, "u_has_a", has_a);
            set_i32(gl, self.program, "u_has_b", has_b);
            set_i32(gl, self.program, "u_has_overlay", has_ov);

            set_f32(gl, self.program, "u_zoom", p.zoom);
            set_vec2(gl, self.program, "u_pan", p.pan_x, p.pan_y);
            set_f32(gl, self.program, "u_rot_rad", p.rot_rad);
            set_f32(gl, self.program, "u_aspect", p.aspect);

            set_f32(gl, self.program, "u_brightness", p.brightness);
            set_f32(gl, self.program, "u_contrast", p.contrast);
            set_f32(gl, self.program, "u_saturation", p.saturation);
            set_f32(gl, self.program, "u_gamma", p.gamma);
            set_f32(gl, self.program, "u_hue_shift", p.hue_shift);
            set_f32(gl, self.program, "u_temperature", p.temperature);
            set_f32(gl, self.program, "u_grayscale", p.grayscale);
            set_f32(gl, self.program, "u_invert", p.invert);

            set_f32(gl, self.program, "u_sharpen", p.sharpen);
            set_f32(gl, self.program, "u_blur_px", scaled_blur);
            set_f32(gl, self.program, "u_vignette", p.vignette);
            set_f32(gl, self.program, "u_flash", p.flash);
            set_f32(gl, self.program, "u_fade", p.fade);
            set_f32(gl, self.program, "u_chroma", p.chroma_aberration);
            set_f32(gl, self.program, "u_mirror_x", p.mirror_x);
            set_f32(gl, self.program, "u_mirror_y", p.mirror_y);
            set_f32(gl, self.program, "u_pixelate", p.pixelate);

            set_i32(gl, self.program, "u_glow_on", i32::from(p.glow_on));
            set_f32(gl, self.program, "u_glow_thresh", p.glow_thresh);
            set_f32(gl, self.program, "u_glow_intensity", p.glow_intensity);
            set_f32(gl, self.program, "u_glow_radius", scaled_glow_r);

            set_vec2(gl, self.program, "u_texel", 1.0 / w, 1.0 / h);
            set_i32(gl, self.program, "u_bypass_fx", i32::from(p.bypass_fx));
            set_i32(
                gl,
                self.program,
                "u_split_compare",
                i32::from(p.split_compare),
            );

            set_i32(gl, self.program, "u_trans_mode", p.trans_mode);
            set_f32(gl, self.program, "u_trans_frac", p.trans_frac);

            gl.disable(glow::DEPTH_TEST);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);

            // Cleanly unbind all touched GL objects so egui's painter state stays pristine
            gl.bind_vertex_array(None);
            gl.use_program(None);
            gl.active_texture(glow::TEXTURE2);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, None);
        }
    }
}

pub fn make_paint_callback(
    rect: egui::Rect,
    state: Arc<Mutex<GpuPreviewState>>,
) -> egui::PaintCallback {
    egui::PaintCallback {
        rect,
        callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |_info, painter| {
            let mut guard = state.lock().unwrap();
            guard.paint(painter.gl());
        })),
    }
}

unsafe fn create_tex_slot(gl: &glow::Context) -> Result<GlTextureSlot, String> {
    let tex = gl.create_texture().map_err(|e| e.to_string())?;
    gl.bind_texture(glow::TEXTURE_2D, Some(tex));
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MIN_FILTER,
        glow::LINEAR as i32,
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MAG_FILTER,
        glow::LINEAR as i32,
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_WRAP_S,
        glow::CLAMP_TO_EDGE as i32,
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_WRAP_T,
        glow::CLAMP_TO_EDGE as i32,
    );
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_BASE_LEVEL, 0);
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAX_LEVEL, 0);
    gl.bind_texture(glow::TEXTURE_2D, None);
    Ok(GlTextureSlot {
        tex,
        w: 0,
        h: 0,
        last_ref: None,
    })
}

unsafe fn upload_slot(gl: &glow::Context, slot: &mut GlTextureSlot, img: &Arc<RgbaImage>) -> bool {
    let w = img.width();
    let h = img.height();
    if w == 0 || h == 0 {
        slot.last_ref = None;
        return false;
    }

    // Weak-reference identity check prevents ABA heap address reuse bugs while skipping unchanged frames
    let same_frame = slot.w == w
        && slot.h == h
        && slot
            .last_ref
            .as_ref()
            .is_some_and(|weak| weak.strong_count() > 0 && std::ptr::eq(weak.as_ptr(), Arc::as_ptr(img)));
    if same_frame {
        return true;
    }

    gl.bind_texture(glow::TEXTURE_2D, Some(slot.tex));
    gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
    gl.pixel_store_i32(glow::UNPACK_ROW_LENGTH, 0);
    if slot.w != w || slot.h != h {
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA8 as i32,
            w as i32,
            h as i32,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(Some(img.as_raw())),
        );
        slot.w = w;
        slot.h = h;
    } else {
        gl.tex_sub_image_2d(
            glow::TEXTURE_2D,
            0,
            0,
            0,
            w as i32,
            h as i32,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(Some(img.as_raw())),
        );
    }
    slot.last_ref = Some(Arc::downgrade(img));
    gl.bind_texture(glow::TEXTURE_2D, None);
    true
}

unsafe fn compile_program(
    gl: &glow::Context,
    vert: &str,
    frag: &str,
) -> Result<glow::Program, String> {
    let vs = compile_shader(gl, glow::VERTEX_SHADER, vert)?;
    let fs = match compile_shader(gl, glow::FRAGMENT_SHADER, frag) {
        Ok(s) => s,
        Err(e) => {
            gl.delete_shader(vs);
            return Err(e);
        }
    };
    let program = match gl.create_program() {
        Ok(p) => p,
        Err(e) => {
            gl.delete_shader(vs);
            gl.delete_shader(fs);
            return Err(e);
        }
    };
    gl.attach_shader(program, vs);
    gl.attach_shader(program, fs);
    gl.link_program(program);
    let ok = gl.get_program_link_status(program);
    let log = gl.get_program_info_log(program);
    gl.detach_shader(program, vs);
    gl.detach_shader(program, fs);
    gl.delete_shader(vs);
    gl.delete_shader(fs);
    if !ok {
        gl.delete_program(program);
        return Err(format!("GLSL link error: {log}"));
    }
    Ok(program)
}

unsafe fn compile_shader(
    gl: &glow::Context,
    kind: u32,
    src: &str,
) -> Result<glow::Shader, String> {
    let sh = gl.create_shader(kind).map_err(|e| e.to_string())?;
    gl.shader_source(sh, src);
    gl.compile_shader(sh);
    if !gl.get_shader_compile_status(sh) {
        let log = gl.get_shader_info_log(sh);
        gl.delete_shader(sh);
        return Err(format!("GLSL compile error: {log}"));
    }
    Ok(sh)
}

unsafe fn set_i32(gl: &glow::Context, prog: glow::Program, name: &str, v: i32) {
    if let Some(loc) = gl.get_uniform_location(prog, name) {
        gl.uniform_1_i32(Some(&loc), v);
    }
}

unsafe fn set_f32(gl: &glow::Context, prog: glow::Program, name: &str, v: f32) {
    if let Some(loc) = gl.get_uniform_location(prog, name) {
        gl.uniform_1_f32(Some(&loc), v);
    }
}

unsafe fn set_vec2(gl: &glow::Context, prog: glow::Program, name: &str, x: f32, y: f32) {
    if let Some(loc) = gl.get_uniform_location(prog, name) {
        gl.uniform_2_f32(Some(&loc), x, y);
    }
}
