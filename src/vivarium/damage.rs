//! Half-open rectangles in top-left framebuffer pixels.
use super::{
    CageLayout, Framebuffer, WAVE_HEIGHT,
    drag::{Presented, ResidentPose},
};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rect {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

impl Rect {
    pub fn full(fb: &Framebuffer) -> Self {
        Self {
            left: 0,
            top: 0,
            right: fb.w,
            bottom: fb.h,
        }
    }

    pub fn intersection(self, other: Self) -> Option<Self> {
        let r = Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        };
        (r.left < r.right && r.top < r.bottom).then_some(r)
    }

    #[cfg(windows)]
    pub fn union(self, other: Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    pub fn rows(self, width: u32) -> impl Iterator<Item = Range<usize>> {
        (self.top..self.bottom).map(move |y| {
            let offset = y as usize * width as usize;
            4 * (offset + self.left as usize)..4 * (offset + self.right as usize)
        })
    }

    fn pose(p: &ResidentPose) -> Self {
        Self {
            left: p.x.max(0) as u32,
            top: p.y.max(0) as u32,
            right: (p.x as i64 + p.w as i64).max(0) as u32,
            bottom: (p.y as i64 + p.h as i64).max(0) as u32,
        }
    }
}

/// Compare in paint order. A reorder or removal also invalidates the old
/// locations. Pointer identity includes the pose, coat, facing and rotation.
pub(crate) fn changes(
    previous: Option<&Presented>,
    poses: &[ResidentPose],
    cage: &CageLayout,
    back: &Framebuffer,
    scale: (f64, f64),
) -> Vec<Rect> {
    let full = Rect::full(back);
    let Some(old) = previous else {
        return vec![full];
    };
    let mut boxes = Vec::new();
    for i in 0..old.poses.len().max(poses.len()) {
        let (a, b) = (old.poses.get(i), poses.get(i));
        if a.zip(b).is_some_and(|(a, b)| a.same_pixels(b)) {
            continue;
        }
        for p in a.into_iter().chain(b) {
            if let Some(r) = full.intersection(Rect::pose(p)) {
                boxes.push(r);
            }
        }
    }
    // Include both extrema and the highlighted surface row. A moving pet
    // below this band receives the water wash again in its own rectangle.
    if cage.water_alpha != 0 {
        let (sx, sy) = scale;
        if let Some(r) = full.intersection(Rect {
            left: (cage.water_bounds.start * sx).floor() as u32,
            right: (cage.water_bounds.end * sx).ceil() as u32,
            top: ((cage.waterline - WAVE_HEIGHT) * sy).floor() as u32,
            bottom: (((cage.waterline + WAVE_HEIGHT) * sy).floor() as u32).saturating_add(1),
        }) {
            boxes.push(r);
        }
    }
    disjoint(boxes, full)
}

// At 1664 × 541, 497 spans still beat a full redraw. At 785 they lost
// that advantage. Bound the work before applying every layer to each span.
const MAX_REGIONS: usize = 512;

/// Split at horizontal edges, then merge overlapping spans in each band.
/// The waterline must never turn a small moving sprite into a full-width box.
fn disjoint(mut boxes: Vec<Rect>, full: Rect) -> Vec<Rect> {
    if boxes.len() <= 1 {
        return boxes;
    }
    let mut edges: Vec<_> = boxes.iter().flat_map(|r| [r.top, r.bottom]).collect();
    edges.sort_unstable();
    edges.dedup();
    boxes.sort_unstable_by_key(|r| r.left);
    let mut result = Vec::<Rect>::new();
    for pair in edges.windows(2) {
        let (top, bottom) = (pair[0], pair[1]);
        for r in boxes.iter().filter(|r| r.top <= top && r.bottom >= bottom) {
            if let Some(last) = result.last_mut()
                && last.top == top
                && last.right >= r.left
            {
                last.right = last.right.max(r.right);
            } else {
                if result.len() == MAX_REGIONS {
                    return vec![full];
                }
                result.push(Rect { top, bottom, ..*r });
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        drag_light::DragLight,
        vivarium::{
            LayoutLoader, LookConfig, VivariumConfig, bake_prop_layers, compose_into, cycle::Cycle,
            habitat::Habitat, inner_rect, over_layer, static_layers,
        },
    };

    fn pet(id: usize, x: i32, y: i32, behind: bool) -> ResidentPose {
        ResidentPose {
            id,
            x,
            y,
            w: 59,
            h: 37,
            behind,
            pivot: (29., 37.),
            foot_x: x as f64,
            rgba: [id as u8 * 80, 30, 50, 183].repeat(59 * 37).into(),
        }
    }

    #[test]
    fn excessive_fragmentation_repaints_the_whole_frame() {
        let full = Rect {
            left: 0,
            top: 0,
            right: 2048,
            bottom: 100,
        };
        let rects = (0..=MAX_REGIONS as u32)
            .map(|i| Rect {
                left: i * 2,
                right: i * 2 + 1,
                top: 5,
                bottom: 10,
            })
            .collect();
        assert_eq!(disjoint(rects, full), vec![full]);
    }

    #[test]
    fn incremental_frames_match_full_composition_through_exits_and_overlaps() {
        let look = LookConfig::default();
        for (habitat, dpi) in [
            (Habitat::Dry, 1.),
            (Habitat::Pond, 1.5),
            (Habitat::Shelters, 2.),
        ] {
            let mut cfg = VivariumConfig {
                habitat,
                display_scale: 0.5,
                backing_scale: dpi,
                ..Default::default()
            };
            let mut loader = LayoutLoader::preset(habitat);
            if habitat == Habitat::Dry {
                cfg.back.opacity = 0.;
            } else {
                cfg.back.kind = crate::vivarium::BackKind::Image;
                cfg.back.image = "forest_floor".into();
            }
            let cage = loader.cage(inner_rect(cfg.logical_w, cfg.logical_h));
            let (mut back, glass) = static_layers(&cfg, &look);
            let (mut frame, shelter, front) = bake_prop_layers(&cfg, &cage, &loader.parts, true);
            over_layer(&mut back, &frame);
            let mut reference = back.clone();
            let scale = (
                back.w as f64 / cfg.logical_w as f64,
                back.h as f64 / cfg.logical_h as f64,
            );
            let x = (cage.water_bounds.start * scale.0) as i32 + 10;
            let y = (cage.waterline * scale.1) as i32 - 15;
            let a = pet(1, x, y, true);
            let b = pet(2, x + 7, y + 3, false);
            let mut moved = a.clone();
            moved.x += 12;
            moved.y += 21;
            moved.behind = false;
            let mut old = None;
            let mut cycle = Cycle::default();
            cycle.update(&cfg, true, false);
            for (i, poses) in [
                vec![],
                vec![a.clone(), b.clone()],
                vec![b.clone(), a.clone()],
                vec![moved.clone(), b.clone()],
                vec![moved.clone(), b.clone()],
                vec![moved.clone(), pet(3, b.x, b.y, false)],
                vec![moved],
                vec![pet(2, -9, -5, true)],
                vec![pet(1, back.w as i32 - 4, back.h as i32 - 7, false)],
                vec![],
                vec![],
            ]
            .into_iter()
            .enumerate()
            {
                let light = if i == 6 {
                    DragLight::Held
                } else {
                    DragLight::Off
                };
                let time = i as f64 * 0.41;
                let mates: Vec<_> = poses.iter().map(ResidentPose::blit).collect();
                let prior = old
                    .as_ref()
                    .filter(|p: &&Presented| light == DragLight::Off && p.light == light);
                let regions = changes(prior, &poses, &cage, &back, scale);
                if i == 10 {
                    assert_eq!(regions.is_empty(), cage.water_alpha == 0);
                    assert!(regions.iter().all(|r| r.bottom - r.top <= 6));
                }
                let paint = |target: &mut Framebuffer, clip| {
                    compose_into(
                        target,
                        &cfg,
                        &look,
                        &back,
                        Some(&glass),
                        shelter.as_ref(),
                        front.as_ref(),
                        &cage,
                        &mates,
                        time,
                        light,
                        clip,
                    );
                    cycle.finish_region(target, clip);
                };
                for (j, &r) in regions.iter().enumerate() {
                    assert!(regions[..j].iter().all(|s| s.intersection(r).is_none()));
                    paint(&mut frame, r);
                }
                paint(&mut reference, Rect::full(&back));
                assert!(frame.rgba == reference.rgba, "{habitat:?} frame {i}");
                old = Some(Presented {
                    origin: (0, 0),
                    light,
                    poses,
                });
            }
        }
    }
}
