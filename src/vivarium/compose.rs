//! Software compose of the glass cage into a straight RGBA framebuffer (top-left origin).
//!
//! Glass is a CPU stand-in for a liquid-glass look: thin panes dim a few
//! percent with a faint turquoise absorption; thick wall slabs go deeper teal.
//! White is only Fresnel / specular on the lips. Backdrop blur is CGS on the
//! window (see `LookConfig::blur`), not a CPU frost of this framebuffer.

use crate::drag_light::DragLight;
use super::damage::Rect;

use super::{
    inner_rect, resolve_layout, BackKind, CageLayout, Layer, LookConfig, PartCatalog,
    VivariumConfig, WALL_GLASS_H, WALL_GLASS_W,
};

#[derive(Clone)]
pub struct Framebuffer {
    pub rgba: Vec<u8>,
    pub w: u32,
    pub h: u32,
}

/// Triangle (bilinear) resize of straight RGBA. Identity when sizes match.
pub fn scale_rgba_triangle(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    let sw = sw.max(1);
    let sh = sh.max(1);
    let dw = dw.max(1);
    let dh = dh.max(1);
    if sw == dw && sh == dh {
        return src.to_vec();
    }
    let Some(img) = image::RgbaImage::from_raw(sw, sh, src.to_vec()) else {
        return src.to_vec();
    };
    image::imageops::resize(&img, dw, dh, image::imageops::FilterType::Triangle).into_raw()
}

/// Sprite blit: `rgba` is `src_w * src_h` straight RGBA; drawn into `w * h`.
pub struct MateBlit<'a> {
    pub behind_shelter: bool,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub src_w: u32,
    pub src_h: u32,
    /// Straight RGBA, row-major, top-left.
    pub rgba: &'a [u8],
}

pub fn compose(
    cfg: &VivariumConfig,
    look: &LookConfig,
    assembly: &super::LayoutConfig,
    parts: &PartCatalog,
    mates: &[MateBlit<'_>],
) -> Framebuffer {
    let (mut back, glass) = static_layers(cfg, look);
    let inner = inner_rect(cfg.logical_w, cfg.logical_h);
    let cage = resolve_layout(inner, assembly, parts);
    let (prop_back, shelter, prop_front) = bake_prop_layers(cfg, &cage, parts, true);
    over_layer(&mut back, &prop_back);
    composite_layers(cfg, look, &back, Some(&glass), shelter.as_ref(), prop_front.as_ref(), &cage, mates, 0.0, DragLight::Off)
}

/// Wallpaper + back pane, and glass-only. Rebuild when look or size changes.
pub fn static_layers(cfg: &VivariumConfig, look: &LookConfig) -> (Framebuffer, Framebuffer) {
    let (pw, ph) = cfg.pixel_size();
    let sx = pw as f64 / cfg.logical_w.max(1) as f64;
    let sy = ph as f64 / cfg.logical_h.max(1) as f64;
    let mut back = Framebuffer {
        rgba: vec![0u8; (pw * ph * 4) as usize],
        w: pw,
        h: ph,
    };
    fill_back(&mut back, cfg);
    draw_back_pane(&mut back, cfg, look, sx, sy);

    let mut glass = Framebuffer {
        rgba: vec![0u8; (pw * ph * 4) as usize],
        w: pw,
        h: ph,
    };
    draw_glass(&mut glass, cfg, look, sx, sy);
    (back, glass)
}

/// Draw behind the furnishings and residents, once per baked layer.
/// The cross section is sampled once, so extra rays do not add work per pixel.
fn draw_basking_beam(fb: &mut Framebuffer, cage: &CageLayout, sx: f64, sy: f64) {
    for lamp in &cage.lamps {
        draw_cone(fb, cage, lamp, sx, sy);
    }
}

fn draw_cone(fb: &mut Framebuffer, cage: &CageLayout, lamp: &super::thermal::Lamp, sx: f64, sy: f64) {
    let (center, top) = lamp.origin;
    let angle = lamp.angle as f64;
    let aperture = lamp.aperture;
    let slope = (angle.to_radians() * 0.5).tan();
    let standard = (super::layout::BEAM_DEFAULT as f64 * 0.5).to_radians().tan();
    let inner = cage.inner;
    let bottom = (inner.y + inner.h) as f64;
    let rays = [
        (-0.77, 0.105, 0.84), (-0.51, 0.19, 0.40), (-0.24, 0.11, 0.28),
        (0.12, 0.23, 0.60), (0.52, 0.14, 0.91), (0.76, 0.09, 0.41),
    ];
    let mut profile = [0_f64; 512];
    let bell = |u: f64| (1. - u.abs()).max(0.).powi(2) * (1. + 2. * u.abs());
    for (i, sample) in profile.iter_mut().enumerate() {
        let u = (i as f64 + 0.5) / 256. - 1.;
        *sample = 0.88 * bell(u);
        for (offset, width, power) in rays {
            *sample += power * bell((u - offset) / width);
        }
    }
    for y in (top.max(inner.y as f64) * sy).ceil() as u32..(bottom * sy) as u32 {
        let depth = (y as f64 + 0.5) / sy - top;
        let radius = aperture + depth * slope;
        let focus = ((aperture + depth * standard) / radius).sqrt();
        let fade = (1. - 0.75 * depth / (bottom - top)).max(0.);
        let strength = 64. * focus * fade * (lamp.watts as f64 / super::layout::DEFAULT_WATTS as f64).sqrt();
        let start = ((center - radius).max(inner.x as f64) * sx).ceil() as u32;
        let end = ((center + radius).min((inner.x + inner.w) as f64) * sx) as u32;
        for x in start..end {
            let u = ((x as f64 + 0.5) / sx - center) / radius;
            let i = ((u + 1.) * 256.) as usize;
            let alpha = (profile[i.min(511)] * strength).round() as u8;
            over(fb, x, y, 255, 226, 156, alpha);
        }
    }
}

/// Bake back/front prop images at framebuffer size. Call on resize / hot-reload.
pub fn bake_prop_layers(
    cfg: &VivariumConfig,
    cage: &CageLayout,
    parts: &PartCatalog,
    lit: bool,
) -> (Framebuffer, Option<Framebuffer>, Option<Framebuffer>) {
    let (pw, ph) = cfg.pixel_size();
    let sx = pw as f64 / cfg.logical_w.max(1) as f64;
    let sy = ph as f64 / cfg.logical_h.max(1) as f64;
    let mut back = Framebuffer {
        rgba: vec![0u8; (pw * ph * 4) as usize],
        w: pw,
        h: ph,
    };
    let blank = || Framebuffer { rgba: vec![0; (pw * ph * 4) as usize], w: pw, h: ph };
    let mut front = None;
    let mut shelter = None;
    if lit { draw_basking_beam(&mut back, cage, sx, sy); }
    if let Some((part, pose)) = cage.bank.as_deref() {
        blit_placed_prop(&mut back, part, *pose, sx, sy, false);
    }
    for inst in &cage.placed {
        let Some(part) = parts.get(&inst.part_id) else {
            continue;
        };
        let fb = match inst.layer {
            Layer::Back => &mut back,
            Layer::Front if inst.shelter_door().is_some() => {
                shelter.get_or_insert_with(blank)
            }
            Layer::Front => front.get_or_insert_with(blank),
        };
        if let Some(wall) = inst.wall_x {
            let pose = inst.pose;
            let clip = if wall <= pose.left { 0.16 } else { 0.84 };
            let joint = pose.left + pose.sw * clip;
            let top = (pose.top - 4.0).max(cage.inner.y as f64);
            let mut metal = |x0: f64, x1: f64, y0: f64, y1: f64| {
                for y in (y0 * sy) as u32..((y1 * sy).ceil() as u32).min(ph) {
                    for x in (x0 * sx) as u32..((x1 * sx).ceil() as u32).min(pw) {
                        over(fb, x, y, 57, 61, 60, 255);
                    }
                }
            };
            metal(wall.min(joint), wall.max(joint), top, top + 2.0);
            metal(joint - 1.2, joint + 1.2, top, pose.top + 2.0);
        }
        let lamp = inst.part_id == "basking_lamp";
        if lamp {
            let p = inst.pose;
            let (x, y) = p.part_to_cage(0.5 * p.sw / p.scale, 0.);
            let left = ((x - 1.45) * sx).max(0.) as u32;
            let right = ((x + 1.45) * sx).ceil().min(pw as f64) as u32;
            for row in (cage.inner.y as f64 * sy) as u32..(y * sy).min(ph as f64) as u32 {
                for col in left..right {
                    let tone = if col == left { 110 } else { 49 };
                    over(fb, col, row, tone, tone + 3, tone + 5, 250);
                }
            }
        }
        let unlit = (!lit && (lamp || inst.part_id == "uvb_tube"))
            || (lamp && !cage.lamps.iter().any(|l| l.index == Some(inst.index)));
        blit_placed_prop(fb, part, inst.pose, sx, sy, unlit);
    }
    (back, shelter, front)
}

pub(crate) fn mirror_rgba(rgba: &[u8], w: u32, h: u32) -> Vec<u8> {
    let w = w as usize;
    let h = h as usize;
    let mut out = vec![0u8; rgba.len()];
    for row in 0..h {
        for col in 0..w {
            let src = (row * w + col) * 4;
            let dst = (row * w + (w - 1 - col)) * 4;
            out[dst..dst + 4].copy_from_slice(&rgba[src..src + 4]);
        }
    }
    out
}

pub(super) fn blit_placed_prop(
    fb: &mut Framebuffer,
    part: &super::layout::Part,
    pose: super::Pose,
    sx: f64,
    sy: f64,
    unlit: bool,
) {
    let dw = (pose.sw * sx).round().max(1.0) as u32;
    let dh = (pose.sh * sy).round().max(1.0) as u32;
    let mut scaled = scale_rgba_triangle(&part.rgba, part.img_w, part.img_h, dw, dh);
    if unlit {
        // Suppress the bright bulb/tube before transforming the fixture. Keep the housing.
        for pixel in scaled.chunks_exact_mut(4) {
            let power = (pixel[0] as u16 + pixel[1] as u16).saturating_sub(260).min(170);
            for channel in &mut pixel[..3] {
                *channel = (*channel as u16 * (255 - power) / 255) as u8;
            }
        }
    }
    let scaled = if pose.flip_x {
        mirror_rgba(&scaled, dw, dh)
    } else {
        scaled
    };
    let ang = pose.angle_deg.to_radians();
    let (rw, rh, rgba, fx, fy) = rotate_rgba_about_foot(&scaled, dw, dh, ang);
    let px = (pose.left * sx + pose.sw * sx * 0.5 - fx).round() as i32;
    let py = ((pose.top + pose.sh) * sy - fy).round() as i32;
    blit_mate(
        fb,
        Rect::full(fb),
        &MateBlit {
            behind_shelter: false,
            x: px,
            y: py,
            w: rw,
            h: rh,
            src_w: rw,
            src_h: rh,
            rgba: &rgba,
        },
    );
}

fn composite_layers(
    cfg: &VivariumConfig,
    look: &LookConfig,
    back: &Framebuffer,
    glass: Option<&Framebuffer>,
    shelter: Option<&Framebuffer>,
    prop_front: Option<&Framebuffer>,
    cage: &CageLayout,
    mates: &[MateBlit<'_>],
    t_sec: f64,
    light: DragLight,
) -> Framebuffer {
    let mut fb = Framebuffer { rgba: Vec::new(), w: 0, h: 0 };
    compose_into(&mut fb, cfg, look, back, glass, shelter, prop_front, cage, mates, t_sec, light, Rect::full(back));
    fb
}

/// Restore the background into the previous frame. Discard obsolete capacity
/// on resize, even when the new dimensions would fit the old allocation.
pub fn compose_into(
    fb: &mut Framebuffer,
    cfg: &VivariumConfig,
    look: &LookConfig,
    back: &Framebuffer,
    glass: Option<&Framebuffer>,
    shelter: Option<&Framebuffer>,
    prop_front: Option<&Framebuffer>,
    cage: &CageLayout,
    mates: &[MateBlit<'_>],
    t_sec: f64,
    light: DragLight,
    clip: Rect,
) {
    debug_assert!(light == DragLight::Off || clip == Rect::full(back));
    if (fb.w, fb.h) != (back.w, back.h) {
        debug_assert_eq!(clip, Rect::full(back));
        *fb = back.clone();
    } else if clip == Rect::full(back) {
        fb.rgba.copy_from_slice(&back.rgba);
    } else {
        for row in clip.rows(fb.w) {
            fb.rgba[row.clone()].copy_from_slice(&back.rgba[row]);
        }
    }
    let sx = fb.w as f64 / cfg.logical_w.max(1) as f64;
    let sy = fb.h as f64 / cfg.logical_h.max(1) as f64;
    for m in mates.iter().filter(|m| m.behind_shelter) {
        blit_mate(fb, clip, m);
    }
    if let Some(facade) = shelter {
        over_region(fb, facade, clip);
    }
    for m in mates.iter().filter(|m| !m.behind_shelter) {
        blit_mate(fb, clip, m);
    }
    if let Some(front) = prop_front {
        over_region(fb, front, clip);
    }
    draw_water(fb, clip, cfg, cage, t_sec, sx, sy);
    let Some(glass) = glass else { return };
    over_region(fb, glass, clip);
    reflect_panes(fb, sx, sy, light);
    let radius = (7.0 * sx.min(sy)).max(3.0);
    apply_round_corners(fb, clip, radius);
    stroke_silhouette(fb, clip, radius, look.outline_width, look.outline);
}

pub(crate) fn over_layer(fb: &mut Framebuffer, src: &Framebuffer) {
    over_region(fb, src, Rect::full(fb));
}

pub(super) fn over_region(fb: &mut Framebuffer, src: &Framebuffer, clip: Rect) {
    let Some(rect) = clip.intersection(Rect::full(src)) else { return };
    for y in rect.top..rect.bottom {
        for x in rect.left..rect.right {
            let o = idx(src, x, y);
            let sa = src.rgba[o + 3];
            if sa != 0 {
                over(fb, x, y, src.rgba[o], src.rgba[o + 1], src.rgba[o + 2], sa);
            }
        }
    }
}

fn fill_back(fb: &mut Framebuffer, cfg: &VivariumConfig) {
    let inner = inner_rect(cfg.logical_w, cfg.logical_h);
    let sx = fb.w as f64 / cfg.logical_w as f64;
    let sy = fb.h as f64 / cfg.logical_h as f64;
    let left = (inner.x as f64 * sx).round() as u32;
    let top = (inner.y as f64 * sy).round() as u32;
    let right = (((inner.x + inner.w) as f64 * sx).round() as u32).min(fb.w);
    let bottom = (((inner.y + inner.h) as f64 * sy).round() as u32).min(fb.h);
    backdrop(fb, cfg, [left, top, right, bottom]);
}

pub(super) fn backdrop(fb: &mut Framebuffer, cfg: &VivariumConfig, [left, top, right, bottom]: [u32; 4]) {
    let (r1, g1, b1, a1) = parse_hex(&cfg.back.color).unwrap_or((216, 224, 228, 255));
    let (r2, g2, b2, a2) = parse_hex(&cfg.back.color2).unwrap_or((185, 198, 204, 255));
    let op = cfg.back.opacity.clamp(0.0, 1.0);
    if op < 0.01 {
        return;
    }
    if cfg.back.kind == BackKind::Image {
        let Some(jpeg) = super::backdrops::ALL.iter().find(|b| b.id == cfg.back.image).and_then(|b| b.jpeg) else { return };
        let Ok(image) = image::load_from_memory(jpeg) else { return };
        if right <= left || bottom <= top { return; }
        let panel = image.resize_to_fill(right - left, bottom - top,
            image::imageops::FilterType::Triangle).to_rgb8();
        for (x, y, pixel) in panel.enumerate_pixels() {
            put(fb, left + x, top + y, pixel[0], pixel[1], pixel[2], (255.0 * op).round() as u8);
        }
        return;
    }
    for y in 0..fb.h {
        let t = if fb.h <= 1 { 0.0 } else { y as f64 / (fb.h - 1) as f64 };
        let (r, g, b, a) = match cfg.back.kind {
            BackKind::Solid => (r1, g1, b1, a1),
            BackKind::Gradient | BackKind::Image => (
                lerp_u8(r1, r2, t),
                lerp_u8(g1, g2, t),
                lerp_u8(b1, b2, t),
                lerp_u8(a1, a2, t),
            ),
        };
        let a = (a as f64 * op).round() as u8;
        for x in 0..fb.w {
            put(fb, x, y, r, g, b, a);
        }
    }
}

fn draw_back_pane(fb: &mut Framebuffer, cfg: &VivariumConfig, look: &LookConfig, sx: f64, sy: f64) {
    if look.back.dim < 0.002 {
        return;
    }
    let inner = inner_rect(cfg.logical_w, cfg.logical_h);
    let x0 = (inner.x as f64 * sx).floor() as u32;
    let y0 = (inner.y as f64 * sy).floor() as u32;
    let x1 = ((inner.x + inner.w) as f64 * sx).ceil().min(fb.w as f64) as u32;
    let y1 = ((inner.y + inner.h) as f64 * sy).ceil().min(fb.h as f64) as u32;
    let tint = look.back.tint();
    for y in y0..y1 {
        for x in x0..x1 {
            overlay_glass(fb, x, y, look.back.dim, 0.0, tint);
        }
    }
}

fn draw_water(
    fb: &mut Framebuffer,
    clip: Rect,
    cfg: &VivariumConfig,
    cage: &CageLayout,
    t_sec: f64,
    sx: f64,
    sy: f64,
) {
    let inner = inner_rect(cfg.logical_w, cfg.logical_h);
    if cage.water_alpha == 0 {
        return;
    }
    let (r, g, b, _) = parse_hex(&cage.water_fill).unwrap_or((90, 160, 170, 255));
    let a = cage.water_alpha;
    let x0 = (cage.water_bounds.start * sx).floor().max(0.0) as u32;
    let x1 = (cage.water_bounds.end * sx).ceil().min(fb.w as f64) as u32;
    let bottom = (inner.y + inner.h) as f64;
    let line_a = a.saturating_add(50).min(120);
    for x in x0.max(clip.left)..x1.min(clip.right) {
        let xl = (x as f64 + 0.5) / sx;
        if !cage.water_bounds.contains(&xl) {
            continue;
        }
        let floor = if cage.clip_water_to_ground {
            cage.preview_water_floor
                .as_ref()
                .and_then(|ys| ys.get((xl - inner.x as f64) as usize))
                .copied()
                .or_else(|| cage.occupancy.skyline_y(xl))
                .unwrap_or(bottom)
        } else {
            bottom
        };
        let y_bot = (floor * sy).ceil().min(fb.h as f64) as u32;
        let surface = cage.water_surface(xl, t_sec);
        let y0 = (surface * sy).floor().max(0.0) as u32;
        for y in y0.max(clip.top)..y_bot.min(clip.bottom) {
            over(fb, x, y, r, g, b, a);
        }
        if y0 < y_bot && (clip.top..clip.bottom).contains(&y0) {
            over(fb, x, y0, r.saturating_add(30), g.saturating_add(20), b.saturating_add(20), line_a);
        }
    }
}

/// Rotate a dest-sized RGBA sprite clockwise in Y-down space about the bottom-center foot.
/// Returns `(rw, rh, rgba, foot_x, foot_y)` so the pivot maps to `(vivi_x, vivi_y)` when blitting.
pub fn rotate_rgba_about_foot(
    src: &[u8],
    w: u32,
    h: u32,
    radians: f64,
) -> (u32, u32, Vec<u8>, f64, f64) {
    let w = w.max(1);
    let h = h.max(1);
    if radians.abs() < 1e-8 {
        return (w, h, src.to_vec(), w as f64 * 0.5, h as f64);
    }
    let (c, s) = (radians.cos(), radians.sin());
    let fx = w as f64 * 0.5;
    let fy = h as f64;
    let corners = [
        (0.0, 0.0),
        (w as f64, 0.0),
        (w as f64, h as f64),
        (0.0, h as f64),
    ];
    let mut min_x = f64::MAX;
    let mut max_x = f64::MIN;
    let mut min_y = f64::MAX;
    let mut max_y = f64::MIN;
    for (px, py) in corners {
        let dx = px - fx;
        let dy = py - fy;
        let rx = dx * c - dy * s;
        let ry = dx * s + dy * c;
        min_x = min_x.min(rx);
        max_x = max_x.max(rx);
        min_y = min_y.min(ry);
        max_y = max_y.max(ry);
    }
    let rw = ((max_x - min_x).ceil() as u32).max(1);
    let rh = ((max_y - min_y).ceil() as u32).max(1);
    let foot_x = -min_x;
    let foot_y = -min_y;
    let mut out = vec![0u8; (rw * rh * 4) as usize];
    for y in 0..rh {
        for x in 0..rw {
            let dx = x as f64 + 0.5 - foot_x;
            let dy = y as f64 + 0.5 - foot_y;
            let sx = dx * c + dy * s + fx;
            let sy = -dx * s + dy * c + fy;
            if sx < 0.0 || sy < 0.0 {
                continue;
            }
            let ix = sx.floor() as i32;
            let iy = sy.floor() as i32;
            if ix < 0 || iy < 0 || ix >= w as i32 || iy >= h as i32 {
                continue;
            }
            let si = ((iy as u32 * w + ix as u32) * 4) as usize;
            let di = ((y * rw + x) * 4) as usize;
            if si + 3 < src.len() && di + 3 < out.len() {
                out[di..di + 4].copy_from_slice(&src[si..si + 4]);
            }
        }
    }
    (rw, rh, out, foot_x, foot_y)
}

fn wall_thickness(sx: f64, sy: f64) -> (f64, f64) {
    ((WALL_GLASS_W as f64 * sx).max(2.0), (WALL_GLASS_H as f64 * sy).max(2.0))
}

/// Restrict the highlight to the active perimeter, leaving the scene unchanged.
fn reflect_panes(fb: &mut Framebuffer, sx: f64, sy: f64, light: DragLight) {
    use super::{EDGE_BOTTOM, EDGE_LEFT, EDGE_RIGHT, EDGE_TOP};
    let (sides, held, resize) = match light {
        DragLight::Off => return,
        DragLight::Resize(edges, active) => (edges, active, true),
        _ => (15, light != DragLight::Hover, false),
    };
    let scale = sx.min(sy).clamp(0.65, 4.);
    let line = (scale * if held { 5. } else { 3. }).round() as u32;
    let radius = line * 2;
    let (w, h) = (fb.w, fb.h);
    for y in 0..h {
        let mut dy = u32::MAX;
        if sides & EDGE_TOP != 0 {
            dy = y;
        }
        if sides & EDGE_BOTTOM != 0 {
            dy = dy.min(h - 1 - y);
        }
        let mut paint = |x: u32| {
            let mut d = dy;
            if sides & EDGE_LEFT != 0 {
                d = d.min(x);
            }
            if sides & EDGE_RIGHT != 0 {
                d = d.min(w - 1 - x);
            }
            if d >= radius {
                return;
            }
            let alpha = if d < line {
                if held || resize { 255 } else { 194 }
            } else {
                ((radius - d) * (if held { 151 } else { 97 }) / line) as u8
            };
            if resize || d == line / 2 {
                over(fb, x, y, 255, 255, 255, alpha);
            } else {
                over(fb, x, y, 43, 222, 255, alpha);
            }
        };
        if dy < radius {
            (0..w).for_each(paint);
        } else {
            (0..radius.min(w))
                .chain(w.saturating_sub(radius).max(radius)..w)
                .for_each(&mut paint);
        }
    }
}

/// Thin face: ~5% turquoise absorption. Thick walls: deeper teal.
/// White is lips / specular only, encoded so premul-over-desktop lightens.
fn draw_glass(fb: &mut Framebuffer, cfg: &VivariumConfig, look: &LookConfig, sx: f64, sy: f64) {
    let inner = inner_rect(cfg.logical_w, cfg.logical_h);
    let ix0 = (inner.x as f64 * sx).floor();
    let iy0 = (inner.y as f64 * sy).floor();
    let ix1 = ((inner.x + inner.w) as f64 * sx).ceil();
    let iy1 = ((inner.y + inner.h) as f64 * sy).ceil();
    let (wall_w, wall_h) = wall_thickness(sx, sy);
    let top_h = (super::TOP_EDGE_H as f64 * sy).max(1.0);
    let face_falloff = (22.0 * sx).max(8.0);
    let spec_x = ix0 + (ix1 - ix0) * look.front.spec_x;
    let spec_sigma = ((ix1 - ix0) * look.front.spec_width).max(4.0);
    let face_tint = look.front.tint();
    let wall_tint = look.side.tint();
    let face_dim = look.front.dim;
    let side_dim = look.side.dim;
    let bottom_dim = (look.side.dim * 1.25).min(1.0);
    let top_dim = look.side.dim * 0.55;

    for y in 0..fb.h {
        let yf = y as f64 + 0.5;
        for x in 0..fb.w {
            let xf = x as f64 + 0.5;
            // Sides run full height; floor/lid sit between them (real tank join).
            let in_left = xf < wall_w;
            let in_right = xf >= fb.w as f64 - wall_w;
            let in_side = in_left || in_right;
            let in_bottom = !in_side && yf >= fb.h as f64 - wall_h;
            let in_top = !in_side && yf < top_h;
            let in_face = !in_side && !in_bottom && !in_top;

            let mut dim = 0.0;
            let mut hl = 0.0;
            let tint = if in_face { face_tint } else { wall_tint };

            if in_face {
                let d = (xf - ix0)
                    .min(ix1 - xf)
                    .min(yf - iy0)
                    .min(iy1 - yf)
                    .max(0.0);
                let t = (1.0 - (d / face_falloff).clamp(0.0, 1.0)).powf(2.6);
                dim = face_dim;
                hl = t * 0.18;
            } else if in_side {
                let across = if in_left {
                    xf / wall_w
                } else {
                    (fb.w as f64 - xf) / wall_w
                }
                .clamp(0.0, 1.0);
                let v_lip = (1.0 - across).powf(5.0) + across.powf(5.0);
                dim = side_dim;
                hl = v_lip.min(1.0) * 0.45;
            } else if in_bottom || in_top {
                let across = if in_bottom {
                    (fb.h as f64 - yf) / wall_h
                } else {
                    yf / top_h
                }
                .clamp(0.0, 1.0);
                let h_lip = (1.0 - across).powf(5.0) + across.powf(5.0);
                dim = if in_bottom { bottom_dim } else { top_dim };
                hl = h_lip.min(1.0) * 0.45;
            }

            if in_face && look.front.spec_strength > 0.001 {
                let dx = (xf - spec_x) / spec_sigma;
                hl += (-0.5 * dx * dx).exp() * look.front.spec_strength;
            }

            overlay_glass(fb, x, y, dim, hl, tint);
        }
    }

    let y0 = iy0.round().clamp(0.0, fb.h as f64 - 1.0) as u32;
    let y1 = (iy1.round() - 1.0).clamp(0.0, fb.h as f64 - 1.0) as u32;
    let x0 = ix0.round().clamp(0.0, fb.w as f64 - 1.0) as u32;
    let x1 = (ix1.round() - 1.0).clamp(0.0, fb.w as f64 - 1.0) as u32;
    let y_bot = fb.h.saturating_sub(1);
    // Top rim and ground contact: full width (sides reach the floor).
    // Floor-plate inner lip: only between the side panes.
    for x in 0..fb.w {
        overlay_glass(fb, x, 0, 0.0, 0.50, face_tint);
        if fb.h > 1 {
            overlay_glass(fb, x, 1, 0.0, 0.22, face_tint);
        }
        overlay_glass(fb, x, y0, 0.0, 0.42, face_tint);
        if y0 + 1 < fb.h {
            overlay_glass(fb, x, y0 + 1, 0.0, 0.20, face_tint);
        }
        overlay_glass(fb, x, y_bot, 0.0, 0.28, face_tint);
        if y_bot > 0 {
            overlay_glass(fb, x, y_bot - 1, 0.0, 0.14, face_tint);
        }
    }
    for x in x0..=x1 {
        overlay_glass(fb, x, y1, 0.0, 0.38, face_tint);
        if y1 > 0 {
            overlay_glass(fb, x, y1 - 1, 0.0, 0.18, face_tint);
        }
    }
    // Inner faces of the side panes, full height (past the floor plate).
    for y in 0..fb.h {
        overlay_glass(fb, x0, y, 0.0, 0.40, face_tint);
        if x0 + 1 < fb.w {
            overlay_glass(fb, x0 + 1, y, 0.0, 0.20, face_tint);
        }
        overlay_glass(fb, x1, y, 0.0, 0.40, face_tint);
        if x1 > 0 {
            overlay_glass(fb, x1 - 1, y, 0.0, 0.20, face_tint);
        }
    }
}

fn apply_round_corners(fb: &mut Framebuffer, clip: Rect, radius: f64) {
    let r = radius.min(fb.w.min(fb.h) as f64 * 0.2).max(1.0);
    let w = fb.w as f64;
    let h = fb.h as f64;
    for y in clip.top..clip.bottom {
        let yf = y as f64 + 0.5;
        if yf >= r && yf <= h - r { continue; }
        for x in clip.left..clip.right {
            let xf = x as f64 + 0.5;
            let cx = if xf < r {
                r
            } else if xf > w - r {
                w - r
            } else {
                continue;
            };
            let cy = if yf < r {
                r
            } else if yf > h - r {
                h - r
            } else {
                continue;
            };
            let d = ((xf - cx) * (xf - cx) + (yf - cy) * (yf - cy)).sqrt();
            let cover = (r - d + 0.5).clamp(0.0, 1.0);
            if cover >= 0.999 {
                continue;
            }
            if cover < 0.01 {
                put(fb, x, y, 0, 0, 0, 0);
            } else {
                let i = idx(fb, x, y);
                fb.rgba[i + 3] = ((fb.rgba[i + 3] as f64) * cover).round() as u8;
            }
        }
    }
}

/// Dark stroke on the rounded-rect silhouette. Native `NSWindow` shadows stay
/// off (opaque backing). Outside coverage only exists at the cut corners.
fn stroke_silhouette(fb: &mut Framebuffer, clip: Rect, radius: f64, width: f64, strength: f64) {
    if strength < 0.01 || width < 0.05 {
        return;
    }
    let r = radius.min(fb.w.min(fb.h) as f64 * 0.2).max(1.0);
    let w = fb.w as f64;
    let h = fb.h as f64;
    let ow = width.max(0.5);
    let edge = (r + ow + 1.0).ceil() as u32;
    for y in clip.top..clip.bottom {
        let py = y as f64 + 0.5;
        let full_row = y < edge || y >= fb.h.saturating_sub(edge);
        let left_end = if full_row { fb.w } else { edge.min(fb.w) };
        let right_start = fb.w.saturating_sub(edge).max(left_end);
        for x in (clip.left..left_end.min(clip.right)).chain(right_start.max(clip.left)..clip.right) {
            let px = x as f64 + 0.5;
            let sd = sd_rounded_box(px, py, w, h, r);
            let t = 1.0 - (sd.abs() / ow).clamp(0.0, 1.0);
            if t <= 0.0 {
                continue;
            }
            let a = if sd >= 0.0 { t * t } else { t };
            let alpha = (strength * a * 255.0).round().clamp(0.0, 255.0) as u8;
            if alpha > 0 {
                over(fb, x, y, 8, 14, 16, alpha);
            }
        }
    }
}

fn sd_rounded_box(px: f64, py: f64, w: f64, h: f64, r: f64) -> f64 {
    let hw = w * 0.5;
    let hh = h * 0.5;
    let dx = (px - hw).abs() - (hw - r);
    let dy = (py - hh).abs() - (hh - r);
    let ax = dx.max(0.0);
    let ay = dy.max(0.0);
    ax.hypot(ay) + dx.max(dy).min(0.0) - r
}

/// `dim`/`hl` are 0..1. Result = dest*(1-d)*(1-h) + tint*d*(1-h) + white*h.
fn overlay_glass(fb: &mut Framebuffer, x: u32, y: u32, dim: f64, hl: f64, tint: (u8, u8, u8)) {
    let d = dim.clamp(0.0, 1.0);
    let h = hl.clamp(0.0, 1.0);
    if d < 0.002 && h < 0.002 {
        return;
    }
    let a = 1.0 - (1.0 - d) * (1.0 - h);
    if a < 1e-6 {
        return;
    }
    let ih = 1.0 - h;
    let pr = (tint.0 as f64 / 255.0) * d * ih + h;
    let pg = (tint.1 as f64 / 255.0) * d * ih + h;
    let pb = (tint.2 as f64 / 255.0) * d * ih + h;
    over(
        fb,
        x,
        y,
        ((pr / a) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((pg / a) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((pb / a) * 255.0).round().clamp(0.0, 255.0) as u8,
        (a * 255.0).round().clamp(0.0, 255.0) as u8,
    );
}

fn blit_mate(fb: &mut Framebuffer, clip: Rect, m: &MateBlit<'_>) {
    let sw = m.src_w.max(1);
    let sh = m.src_h.max(1);
    for row in 0..m.h {
        let dy = m.y + row as i32;
        if dy < clip.top as i32 || dy >= clip.bottom as i32 {
            continue;
        }
        let sy = row as u64 * sh as u64 / m.h.max(1) as u64;
        for col in 0..m.w {
            let dx = m.x + col as i32;
            if dx < clip.left as i32 || dx >= clip.right as i32 {
                continue;
            }
            let sx = col as u64 * sw as u64 / m.w.max(1) as u64;
            let i = ((sy * sw as u64 + sx) * 4) as usize;
            if i + 3 >= m.rgba.len() {
                continue;
            }
            over(
                fb,
                dx as u32,
                dy as u32,
                m.rgba[i],
                m.rgba[i + 1],
                m.rgba[i + 2],
                m.rgba[i + 3],
            );
        }
    }
}

fn put(fb: &mut Framebuffer, x: u32, y: u32, r: u8, g: u8, b: u8, a: u8) {
    let i = idx(fb, x, y);
    fb.rgba[i] = r;
    fb.rgba[i + 1] = g;
    fb.rgba[i + 2] = b;
    fb.rgba[i + 3] = a;
}

pub(super) fn over(fb: &mut Framebuffer, x: u32, y: u32, sr: u8, sg: u8, sb: u8, sa: u8) {
    if sa == 0 {
        return;
    }
    let i = idx(fb, x, y);
    let sa = sa as f64 / 255.0;
    let da = fb.rgba[i + 3] as f64 / 255.0;
    let out_a = sa + da * (1.0 - sa);
    if out_a < 1e-6 {
        return;
    }
    let ia = 1.0 - sa;
    fb.rgba[i] = ((sr as f64 * sa + fb.rgba[i] as f64 * da * ia) / out_a).round() as u8;
    fb.rgba[i + 1] = ((sg as f64 * sa + fb.rgba[i + 1] as f64 * da * ia) / out_a).round() as u8;
    fb.rgba[i + 2] = ((sb as f64 * sa + fb.rgba[i + 2] as f64 * da * ia) / out_a).round() as u8;
    fb.rgba[i + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

fn idx(fb: &Framebuffer, x: u32, y: u32) -> usize {
    ((y * fb.w + x) * 4) as usize
}

fn lerp_u8(a: u8, b: u8, t: f64) -> u8 {
    (a as f64 + (b as f64 - a as f64) * t).round() as u8
}

pub fn parse_hex(s: &str) -> Option<(u8, u8, u8, u8)> {
    let t = s.trim().trim_start_matches('#');
    match t.len() {
        6 => {
            let n = u32::from_str_radix(t, 16).ok()?;
            Some((((n >> 16) & 0xff) as u8, ((n >> 8) & 0xff) as u8, (n & 0xff) as u8, 255))
        }
        8 => {
            let n = u32::from_str_radix(t, 16).ok()?;
            Some((
                ((n >> 24) & 0xff) as u8,
                ((n >> 16) & 0xff) as u8,
                ((n >> 8) & 0xff) as u8,
                (n & 0xff) as u8,
            ))
        }
        _ => None,
    }
}

/// Convert straight RGBA to premultiplied BGRA for `UpdateLayeredWindow`.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn rgba_to_bgra_premul(rgba: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; rgba.len()];
    write_bgra_premul(&mut out, rgba);
    out
}

pub fn write_bgra_premul(out: &mut [u8], rgba: &[u8]) {
    assert_eq!(out.len(), rgba.len());
    for (src, dst) in rgba.chunks_exact(4).zip(out.chunks_exact_mut(4)) {
        let a = src[3] as u16;
        dst[0] = ((src[2] as u16 * a) / 255) as u8;
        dst[1] = ((src[1] as u16 * a) / 255) as u8;
        dst[2] = ((src[0] as u16 * a) / 255) as u8;
        dst[3] = src[3];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vivarium::{load_part_catalog, LayoutConfig, LookConfig, VivariumConfig};

    fn alpha_at(fb: &Framebuffer, x: u32, y: u32) -> u8 {
        fb.rgba[idx(fb, x, y) + 3]
    }

    fn compose_default(cfg: &VivariumConfig, look: &LookConfig, mates: &[MateBlit<'_>]) -> Framebuffer {
        compose(cfg, look, &LayoutConfig::default(), &load_part_catalog(), mates)
    }

    /// Premul-over a mid gray, matching Cocoa/Win window compositing.
    fn over_gray(fb: &Framebuffer, x: u32, y: u32, dst: u8) -> u8 {
        let i = idx(fb, x, y);
        let a = fb.rgba[i + 3] as u16;
        let pr = (fb.rgba[i] as u16 * a) / 255;
        (pr + dst as u16 * (255 - a) / 255) as u8
    }

    #[test]
    fn wider_lamp_beams_dim_the_center_and_reach_farther() {
        let parts = load_part_catalog();
        let mut layout: LayoutConfig = toml::from_str(super::super::habitat::Habitat::Pond.builtin()).unwrap();
        let inner = inner_rect(1280, 480);
        let mut sample = |degrees| {
            let lamp = layout.instances.iter_mut().find(|i| i.part == "basking_lamp").unwrap();
            lamp.beam_deg = degrees;
            let cage = resolve_layout(inner, &layout, &parts);
            let (x, y) = cage.lamps[0].origin;
            let mut fb = Framebuffer { w: 1280, h: 480, rgba: vec![0; 1280 * 480 * 4] };
            draw_basking_beam(&mut fb, &cage, 1., 1.);
            let row = y as u32 + 180;
            assert_eq!(alpha_at(&fb, x as u32, y as u32 - 1), 0);
            let width = (0..fb.w).filter(|&col| alpha_at(&fb, col, row) > 0).count();
            (width, alpha_at(&fb, x as u32, row))
        };
        let (spot_w, spot_a) = sample(10);
        let (normal_w, normal_a) = sample(50);
        let (flood_w, flood_a) = sample(90);
        assert!(spot_w < normal_w && normal_w < flood_w);
        assert!(spot_a > normal_a && normal_a > flood_a);
    }

    #[test]
    fn only_selected_edges_light_up() {
        use super::super::{EDGE_BOTTOM, EDGE_LEFT, EDGE_RIGHT, EDGE_TOP};
        let base = Framebuffer {
            w: 161,
            h: 79,
            rgba: [25, 84, 95, 255].repeat(161 * 79),
        };
        for scale in [0.75, 1., 1.5, 2.] {
            for sides in [
                EDGE_BOTTOM,
                EDGE_TOP,
                EDGE_RIGHT,
                EDGE_LEFT,
                EDGE_LEFT | EDGE_TOP,
                EDGE_BOTTOM | EDGE_RIGHT,
                EDGE_LEFT | EDGE_BOTTOM,
                EDGE_RIGHT | EDGE_TOP,
            ] {
                let mut fb = base.clone();
                reflect_panes(&mut fb, scale, scale, DragLight::Resize(sides, true));
                for (bit, x, y) in [
                    (EDGE_TOP, 80, 1),
                    (EDGE_BOTTOM, 80, 77),
                    (EDGE_LEFT, 1, 39),
                    (EDGE_RIGHT, 159, 39),
                    (0, 80, 39),
                ] {
                    let i = idx(&fb, x, y);
                    assert_eq!(fb.rgba[i] == 255, sides & bit != 0);
                }
            }
        }
    }

    #[test]
    fn prop_source_density_does_not_change_its_footprint() {
        let pose = super::super::Pose {
            flip_x: false,
            left: 8.,
            top: 8.,
            sw: 40.,
            sh: 20.,
            angle_deg: 0.,
            scale: 1.,
        };
        for density in [1, 2] {
            let (img_w, img_h) = (40 * density, 20 * density);
            let part = super::super::layout::Part {
                entrance_x: None,
                solid: false,
                id: "sample".into(),
                name: "Sample".into(),
                allow_back: true,
                allow_front: false,
                dest_w: 40,
                dest_h: 20,
                img_w,
                img_h,
                rgba: vec![255; (img_w * img_h * 4) as usize],
            };
            for (scale, left, w, h) in [(1., 8, 40, 20), (1.5, 12, 60, 30), (2., 16, 80, 40)] {
                let mut fb = Framebuffer {
                    w: 100,
                    h: 60,
                    rgba: vec![0; 100 * 60 * 4],
                };
                blit_placed_prop(&mut fb, &part, pose, scale, scale, false);
                for (i, pixel) in fb.rgba.chunks_exact(4).enumerate() {
                    let expected =
                        (left..left + w).contains(&(i % 100)) && (left..left + h).contains(&(i / 100));
                    assert_eq!(
                        pixel[3] != 0,
                        expected,
                        "source {density}x, display {scale}x, pixel {i}"
                    );
                }
            }
        }
    }

    #[test]
    fn scale_rgba_triangle_is_identity_when_same_size() {
        let src = vec![10u8, 20, 30, 255, 40, 50, 60, 128];
        let out = scale_rgba_triangle(&src, 2, 1, 2, 1);
        assert_eq!(out, src);
    }

    #[test]
    fn static_cage_pixels_are_time_independent_but_water_is_live() {
        use crate::vivarium::{LayoutLoader, habitat::Habitat};
        for habitat in [Habitat::Dry, Habitat::Pond] {
            let cfg = VivariumConfig { habitat, display_scale: 0.5, ..Default::default() };
            let look = LookConfig::default();
            let mut loader = LayoutLoader::preset(habitat);
            let cage = loader.cage(inner_rect(cfg.logical_w, cfg.logical_h));
            let (mut back, glass) = static_layers(&cfg, &look);
            let (props, shelter, front) = bake_prop_layers(&cfg, &cage, &loader.parts, true);
            over_layer(&mut back, &props);
            let frame = |time| {
                let fb = composite_layers(
                    &cfg, &look, &back, Some(&glass), shelter.as_ref(), front.as_ref(), &cage,
                    &[], time, DragLight::Off,
                );
                rgba_to_bgra_premul(&fb.rgba)
            };
            assert_eq!(frame(0.) == frame(1.), cage.water_alpha == 0);
        }
    }

    #[test]
    fn night_extinguishes_both_beams_and_day_respects_each_power_setting() {
        use crate::vivarium::{edit, habitat::Habitat};
        let cfg = VivariumConfig {
            habitat: Habitat::Pond,
            logical_w: 1280,
            logical_h: 416,
            display_scale: 1.,
            ..Default::default()
        };
        let parts = load_part_catalog();
        let inner = inner_rect(cfg.logical_w, cfg.logical_h);
        let mut layout: LayoutConfig = toml::from_str(cfg.habitat.builtin()).unwrap();
        let left = edit::add(&mut layout, "basking_lamp", &parts).unwrap();
        layout.instances[left].center_fraction = Some(0.14);
        layout.instances[left].y = edit::PX_PER_CM * 4.;
        let cage = resolve_layout(inner, &layout, &parts);
        assert_eq!(cage.lamps.len(), 2);
        let render = |scene, day| bake_prop_layers(&cfg, scene, &parts, day).0;
        let day = render(&cage, true);
        let night = render(&cage, false);
        layout.instances[left].watts = 0;
        let one = resolve_layout(inner, &layout, &parts);
        let morning = render(&one, true);
        for lamp in &cage.lamps {
            let (x, y) = lamp.origin;
            let beam = |frame| alpha_at(frame, x as u32, y as u32 + 40);
            assert!(beam(&day) > 0);
            assert_eq!(beam(&night), 0);
            assert_eq!(beam(&morning) > 0, lamp.index != Some(left));
        }
        // A fixture already switched off by the user must look the same at night.
        assert!(night.rgba == render(&one, false).rgba);
    }

    #[test]
    fn night_lamps_lose_their_beam_but_keep_the_same_walk_surface() {
        use crate::vivarium::{LayoutLoader, habitat::Habitat};
        let cfg = VivariumConfig { habitat: Habitat::Pond, ..Default::default() };
        let mut loader = LayoutLoader::preset(cfg.habitat);
        let inner = inner_rect(cfg.logical_w, cfg.logical_h);
        let cage = loader.cage(inner);
        let (lit, _, _) = bake_prop_layers(&cfg, &cage, &loader.parts, true);
        let (dark, _, _) = bake_prop_layers(&cfg, &cage, &loader.parts, false);
        assert!(lit.rgba.chunks_exact(4).zip(dark.rgba.chunks_exact(4))
            .any(|(a, b)| a[3] > 0 && b[3] == 0));
        assert!(std::rc::Rc::ptr_eq(&cage, &loader.cage(inner)));
    }

    #[test]
    fn reused_frame_replaces_every_pixel_and_releases_old_sizes() {
        let look = LookConfig::default();
        let mut frame = Framebuffer { rgba: vec![255; 1024 * 1024 * 4], w: 1024, h: 1024 };
        for scale in [0.5, 1., 0.5] {
            let cfg = VivariumConfig {
                display_scale: scale, backing_scale: 1., ..Default::default()
            };
            let mut loader = crate::vivarium::LayoutLoader::preset(cfg.habitat);
            let cage = loader.cage(inner_rect(cfg.logical_w, cfg.logical_h));
            let (mut back, glass) = static_layers(&cfg, &look);
            let (props, shelter, front) = bake_prop_layers(&cfg, &cage, &loader.parts, true);
            over_layer(&mut back, &props);
            let mut storage = None;
            for time in [0., 1., 2.] {
                frame.rgba.fill(255);
                compose_into(&mut frame, &cfg, &look, &back, Some(&glass), shelter.as_ref(),
                    front.as_ref(), &cage, &[], time, DragLight::Off, Rect::full(&back));
                let expected = composite_layers(&cfg, &look, &back, Some(&glass), shelter.as_ref(),
                    front.as_ref(), &cage, &[], time, DragLight::Off);
                assert!(frame.rgba == expected.rgba);
                assert_eq!(frame.rgba.capacity(), back.rgba.len());
                let ptr = frame.rgba.as_ptr();
                assert_eq!(*storage.get_or_insert(ptr), ptr);
            }
        }
    }

    #[test]
    fn compose_fills_pixels() {
        let cfg = VivariumConfig::default();
        let fb = compose_default(&cfg, &LookConfig::default(), &[]);
        assert!(fb.w > 0 && fb.h > 0);
        assert_eq!(fb.rgba.len(), (fb.w * fb.h * 4) as usize);
        let opaque = fb.rgba.chunks(4).filter(|p| p[3] > 0).count();
        assert!(opaque > 100);
    }

    #[test]
    fn mirrored_landing_paints_the_same_left_rising_slope_the_turtle_walks() {
        use crate::vivarium::{LayoutLoader, habitat::{Habitat, logical_width}};
        let inner = inner_rect(logical_width(120), 464);
        let mut loader = LayoutLoader::preset(Habitat::Pond);
        let cage = loader.cage(inner);
        let ramp = cage.placed.iter().find(|p| p.part_id == "shore_ramp").unwrap();
        let part = &loader.parts["shore_ramp"];
        let mut fb = Framebuffer {
            w: logical_width(120), h: 464,
            rgba: vec![0; (logical_width(120) * 464 * 4) as usize],
        };
        blit_placed_prop(&mut fb, part, ramp.pose, 1.0, 1.0, false);
        let painted_top = |fraction: f64| {
            let x = (ramp.pose.left + ramp.pose.sw * fraction) as u32;
            let top = (0..fb.h).find(|&y| alpha_at(&fb, x, y) > 32).unwrap();
            let ground = cage.occupancy.skyline_y(x as f64).unwrap();
            assert!((ground - top as f64).abs() <= 2.0);
            top
        };
        assert!(painted_top(0.15) + 40 < painted_top(0.85));
    }

    #[test]
    fn pond_water_stops_at_the_bank_and_leaves_the_sand_cross_section_dry() {
        let cfg = VivariumConfig::default();
        let inner = inner_rect(cfg.logical_w, cfg.logical_h);
        let mut loader =
            crate::vivarium::LayoutLoader::preset(crate::vivarium::habitat::Habitat::Pond);
        let cage = loader.cage(inner);
        let mut fb = Framebuffer {
            w: cfg.logical_w,
            h: cfg.logical_h,
            rgba: vec![0; (cfg.logical_w * cfg.logical_h * 4) as usize],
        };
        let clip = Rect::full(&fb);
        draw_water(&mut fb, clip, &cfg, &cage, 0.0, 1.0, 1.0);
        let pool = inner.x + inner.w / 4;
        let land = inner.x + inner.w * 3 / 4;
        let below_surface = cage.waterline as u32 + 10;
        assert!(alpha_at(&fb, pool, below_surface) > 0);
        assert_eq!(alpha_at(&fb, land, below_surface), 0);
        let below_sand = cage.occupancy.skyline_y(pool as f64).unwrap().ceil() as u32 + 1;
        assert_eq!(alpha_at(&fb, pool, below_sand), 0);
    }

    #[test]
    fn prop_and_water_washes_are_visible() {
        let cfg = VivariumConfig::default();
        let fb = compose_default(&cfg, &LookConfig::default(), &[]);
        let inner = inner_rect(cfg.logical_w, cfg.logical_h);
        let sx = fb.w as f64 / cfg.logical_w as f64;
        let sy = fb.h as f64 / cfg.logical_h as f64;
        let soil_x = ((inner.x as f64 + 80.0) * sx).round() as u32;
        let soil_y = ((inner.y as f64 + inner.h as f64 - 40.0) * sy).round() as u32;
        let wx = ((inner.x as f64 + inner.w as f64 * 0.88) * sx).round() as u32;
        let wy = ((inner.y as f64 + inner.h as f64 - 20.0) * sy).round() as u32;
        assert!(
            alpha_at(&fb, soil_x.min(fb.w - 1), soil_y.min(fb.h - 1)) > 80,
            "soil prop should be visible"
        );
        let water_g = {
            let i = idx(&fb, wx.min(fb.w - 1), wy.min(fb.h - 1));
            fb.rgba[i + 1]
        };
        let air_g = {
            let ay = ((inner.y as f64 + inner.h as f64 * 0.2) * sy).round() as u32;
            let i = idx(&fb, wx.min(fb.w - 1), ay.min(fb.h - 1));
            fb.rgba[i + 1]
        };
        assert!(water_g > air_g, "water overlay should tint teal ({water_g} vs {air_g})");
    }

    #[test]
    fn glass_center_dims_rim_brightens() {
        let cfg = VivariumConfig::default();
        let fb = compose_default(&cfg, &LookConfig::default(), &[]);
        let cx = fb.w / 2;
        // Sample above the waterline so the air column stays a thin glass tint.
        let inner = inner_rect(cfg.logical_w, cfg.logical_h);
        let sy = fb.h as f64 / cfg.logical_h as f64;
        let cy = ((inner.y as f64 + inner.h as f64 * 0.2) * sy).round() as u32;
        let dst = 180u8;
        let center = over_gray(&fb, cx, cy, dst);
        let sx = fb.w as f64 / cfg.logical_w as f64;
        let wall_mid_x = ((inner.x as f64 * sx) * 0.5).round() as u32;
        let lip_x = (inner.x as f64 * sx).round() as u32;
        let wx = wall_mid_x.min(fb.w - 1);
        let wall_mid = over_gray(&fb, wx, cy, dst);
        let lip = over_gray(&fb, lip_x.min(fb.w - 1), cy, dst);
        let top_lip = over_gray(&fb, cx, 3, dst);
        let wi = idx(&fb, wx, cy);
        assert!(center < dst, "center should dim ({center} vs {dst})");
        let air_a = alpha_at(&fb, cx, cy);
        let water_y = ((inner.y as f64 + inner.h as f64 * 0.88) * sy).round() as u32;
        let water_a = alpha_at(&fb, cx, water_y.min(fb.h - 1));
        assert!(air_a < 80, "air column stays a thin tint ({air_a})");
        assert!(water_a > air_a, "water overlay raises alpha ({water_a} vs {air_a})");
        assert!(wall_mid < dst, "wall mid should dim ({wall_mid} vs {dst})");
        assert!(fb.rgba[wi + 1] > fb.rgba[wi], "wall mid should be teal");
        assert!(lip > dst, "inner lip should brighten ({lip} vs {dst})");
        assert!(lip > wall_mid, "lip {lip} vs wall mid {wall_mid}");
        assert!(top_lip > dst, "top inner lip should brighten ({top_lip} vs {dst})");
        let side_foot = over_gray(&fb, wx, fb.h.saturating_sub(4), dst);
        assert!(
            side_foot < dst + 8,
            "side pane should reach the floor without a white square ({side_foot})"
        );
        assert!(
            alpha_at(&fb, 0, 0) < 50,
            "outer corners stay mostly clear ({})",
            alpha_at(&fb, 0, 0)
        );
        let edge = over_gray(&fb, cx, 0, 220);
        let inset = over_gray(&fb, cx, 3, 220);
        assert!(edge < 220, "outer edge should darken ({edge})");
        assert!(edge < inset, "outline sits outside the white lip ({edge} vs {inset})");
    }

    #[test]
    fn rotate_identity_at_zero() {
        let src = vec![10u8, 20, 30, 255, 40, 50, 60, 128];
        let (w, h, out, fx, fy) = rotate_rgba_about_foot(&src, 2, 1, 0.0);
        assert_eq!((w, h), (2, 1));
        assert_eq!(out, src);
        assert!((fx - 1.0).abs() < 1e-9);
        assert!((fy - 1.0).abs() < 1e-9);
    }

    #[test]
    fn rotate_ramp_angle_grows_bounds() {
        let src = vec![255u8, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255];
        let (w, h, out, fx, fy) = rotate_rgba_about_foot(&src, 2, 2, 30f64.to_radians());
        assert!(w > 2 || h > 2, "rotated sprite should expand");
        assert_eq!(out.len(), (w * h * 4) as usize);
        assert!(fx > 0.0 && fy > 0.0);
        assert!(out.chunks(4).any(|p| p[3] > 0));
    }

    #[test]
    fn built_in_backdrops_fill_only_the_inner_pane() {
        let mut cfg = VivariumConfig { display_scale: 1.0, logical_w: 480, logical_h: 280, ..Default::default() };
        cfg.back.kind = BackKind::Image;
        cfg.back.opacity = 1.0;
        let inner = inner_rect(cfg.logical_w, cfg.logical_h);
        let mut colors = Vec::new();
        for backdrop in super::super::backdrops::ALL.iter().filter(|b| b.jpeg.is_some()) {
            cfg.back.image = backdrop.id.into();
            let mut fb = Framebuffer { rgba: vec![0; 480*280*4], w: 480, h: 280 };
            fill_back(&mut fb, &cfg);
            assert_eq!(alpha_at(&fb, inner.x - 1, 150), 0);
            assert_eq!(alpha_at(&fb, inner.x, inner.y), 255);
            assert_eq!(alpha_at(&fb, inner.x+inner.w-1, inner.y+inner.h-1), 255);
            let at = idx(&fb, 240, 140);
            colors.push(fb.rgba[at..at+3].to_vec());
        }
        assert_ne!(colors[0], colors[1]);
    }

    #[test]
    fn the_facade_covers_only_the_resting_pet() {
        use crate::vivarium::{LayoutLoader, habitat::Habitat};
        let cfg = VivariumConfig { display_scale: 1.0, ..VivariumConfig::default() };
        let mut loader = LayoutLoader::preset(Habitat::Dry);
        let cage = loader.cage(inner_rect(cfg.logical_w, cfg.logical_h));
        let hide = cage.placed.iter().find(|p| p.shelter_door().is_some()).unwrap();
        let x = (hide.pose.left + hide.pose.sw * 0.9) as i32;
        let y = (hide.pose.top + hide.pose.sh * 0.65) as i32;
        let look = LookConfig::default();
        let marker = [255, 0, 255, 255];
        let pet = |x, behind_shelter| MateBlit {
            behind_shelter, x, y, w: 1, h: 1, src_w: 1, src_h: 1, rgba: &marker,
        };
        let empty = compose(&cfg, &look, &loader.current, &loader.parts, &[]);
        let both = compose(&cfg, &look, &loader.current, &loader.parts,
            &[pet(x, true), pet(x + 1, false)]);
        let pixel = |frame: &Framebuffer, x| {
            let i = idx(frame, x as u32, y as u32);
            [frame.rgba[i], frame.rgba[i + 1], frame.rgba[i + 2]]
        };
        assert!(pixel(&both, x).iter().zip(pixel(&empty, x)).all(|(a, b)| a.abs_diff(b) < 12));
        assert!(pixel(&both, x + 1)[2] > pixel(&empty, x + 1)[2] + 50);
    }

    #[test]
    fn front_glass_tints_mates() {
        let cfg = VivariumConfig::default();
        let look = LookConfig::default();
        let inner = inner_rect(cfg.logical_w, cfg.logical_h);
        let sx = cfg.pixel_size().0 as f64 / cfg.logical_w as f64;
        let sy = cfg.pixel_size().1 as f64 / cfg.logical_h as f64;
        let x = ((inner.x + inner.w / 2) as f64 * sx).round() as i32;
        let y = ((inner.y + inner.h / 2) as f64 * sy).round() as i32;
        let pix = [255u8, 220, 40, 255];
        let mates = [MateBlit {
            behind_shelter: false,
            x,
            y,
            w: 1,
            h: 1,
            src_w: 1,
            src_h: 1,
            rgba: &pix,
        }];
        let fb = compose_default(&cfg, &look, &mates);
        let i = idx(&fb, x as u32, y as u32);
        assert_ne!(&fb.rgba[i..i + 4], &pix, "front glass should cover the mate");
    }
}
