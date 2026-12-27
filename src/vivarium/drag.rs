//! Picking and carrying a single visible resident in cage framebuffer coordinates.
use super::{Framebuffer, InnerRect, MateBlit};
use crate::drag_light::DragLight;
use std::rc::Rc;

#[derive(Clone)]
pub struct ResidentPose {
    pub id: usize,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub rgba: Rc<[u8]>,
    pub behind: bool,
    /// Rotation pivot in sprite pixels, relative to the unpadded top left.
    pub pivot: (f64, f64),
    /// Foot position in logical cage coordinates for drop targeting.
    pub foot_x: f64,
}

/// Inputs that can change the visible pixels of an otherwise static layered window.
/// Keep the Rc alive so pointer identity cannot be reused by a different sprite.
pub(crate) struct Presented {
    pub origin: (i32, i32),
    pub light: DragLight,
    pub poses: Vec<ResidentPose>,
}

#[cfg(any(windows, test))]
impl Presented {
    pub fn matches(&self, origin: (i32, i32), light: DragLight, poses: &[ResidentPose]) -> bool {
        self.origin == origin
            && self.light == light
            && self.poses.len() == poses.len()
            && self.poses.iter().zip(poses).all(|(a, b)| a.same_pixels(b))
    }
}

impl ResidentPose {
    pub(super) fn same_pixels(&self, other: &Self) -> bool {
        (self.x, self.y, self.w, self.h, self.behind)
            == (other.x, other.y, other.w, other.h, other.behind)
            && Rc::ptr_eq(&self.rgba, &other.rgba)
    }

    pub fn blit(&self) -> MateBlit<'_> {
        MateBlit {
            behind_shelter: self.behind,
            x: self.x,
            y: self.y,
            w: self.w,
            h: self.h,
            src_w: self.w,
            src_h: self.h,
            rgba: &self.rgba,
        }
    }

    fn contains(&self, (x, y): (i32, i32)) -> bool {
        let (x, y) = (x - self.x, y - self.y);
        x >= 0
            && y >= 0
            && x < self.w as i32
            && y < self.h as i32
            && self.rgba[((y as u32 * self.w + x as u32) * 4 + 3) as usize] > 8
    }
}

struct Grab {
    pose: ResidentPose,
    start: (i32, i32),
    delta: (i32, i32),
    moved: bool,
}

struct LitSprite {
    source: Rc<[u8]>,
    level: DragLight,
    pivot: (f64, f64),
    pixels: Rc<[u8]>,
}

#[derive(Default)]
pub struct ResidentDrag {
    poses: Vec<ResidentPose>,
    pub hover: Option<usize>,
    grab: Option<Grab>,
    lit: Option<LitSprite>,
}

impl ResidentDrag {
    pub fn pick(
        &self,
        point: (i32, i32),
        front: Option<&Framebuffer>,
        shelter: Option<&Framebuffer>,
    ) -> Option<usize> {
        let opaque = |layer: &Framebuffer| {
            let (x, y) = point;
            x >= 0
                && y >= 0
                && x < layer.w as i32
                && y < layer.h as i32
                && layer.rgba[((y as u32 * layer.w + x as u32) * 4 + 3) as usize] >= 250
        };
        if front.is_some_and(opaque) {
            return None;
        }
        for behind in [false, true] {
            if behind && shelter.is_some_and(opaque) {
                break;
            }
            if let Some(pose) = self
                .poses
                .iter()
                .rev()
                .find(|p| p.behind == behind && p.contains(point))
            {
                return Some(pose.id);
            }
        }
        None
    }

    pub fn captured(&self) -> Option<usize> {
        self.grab.as_ref().map(|g| g.pose.id)
    }

    pub fn grab_anchor(&self) -> Option<(f64, f64)> {
        let g = self.grab.as_ref()?;
        Some((
            (g.start.0 - g.pose.x) as f64 / g.pose.w as f64,
            (g.start.1 - g.pose.y) as f64 / g.pose.h as f64,
        ))
    }

    pub fn light_pose(&mut self, p: &mut ResidentPose, level: DragLight) {
        if !self.lit.as_ref().is_some_and(|cached| {
            Rc::ptr_eq(&cached.source, &p.rgba) && cached.level == level && cached.pivot == p.pivot
        }) {
            let rgba = crate::drag_light::decorate(&p.rgba, p.w, p.h, level, p.pivot);
            self.lit = Some(LitSprite {
                source: p.rgba.clone(),
                level,
                pivot: p.pivot,
                pixels: rgba.into(),
            });
        }
        let pad = crate::drag_light::padding(p.w, p.h);
        p.x -= pad as i32;
        p.y -= pad as i32;
        p.w += pad * 2;
        p.h += pad * 2;
        p.rgba = self.lit.as_ref().unwrap().pixels.clone();
    }

    pub fn begin(&mut self, id: usize, start: (i32, i32)) -> bool {
        let Some(pose) = self.poses.iter().find(|p| p.id == id) else {
            return false;
        };
        self.grab = Some(Grab {
            pose: pose.clone(),
            start,
            delta: (0, 0),
            moved: false,
        });
        self.hover = None;
        true
    }

    pub fn move_to(&mut self, point: (i32, i32), inner: InnerRect, sx: f64, sy: f64) {
        let Some(g) = &mut self.grab else { return };
        let bounded = |start: i32, size: u32, low: u32, extent: u32, scale: f64, delta: i32| {
            let lo = (low as f64 * scale).round() as i32 - start;
            let hi = ((low + extent) as f64 * scale).round() as i32 - size as i32 - start;
            delta.clamp(lo.min(0), hi.max(0))
        };
        g.delta = (
            bounded(
                g.pose.x,
                g.pose.w,
                inner.x,
                inner.w,
                sx,
                point.0 - g.start.0,
            ),
            bounded(
                g.pose.y,
                g.pose.h,
                inner.y,
                inner.h,
                sy,
                point.1 - g.start.1,
            ),
        );
        // The pointer may move even when the glass limits the sprite.
        g.moved |= point != g.start;
    }

    pub fn held_foot_x(&self, sx: f64) -> Option<f64> {
        self.grab
            .as_ref()
            .map(|g| g.pose.foot_x + f64::from(g.delta.0) / sx)
    }

    pub fn cancel(&mut self) {
        self.grab = None;
        self.hover = None;
    }

    /// Retain the visible geometry for the next mouse event and reuse the lit
    /// pixels while a pose stays the same, even as its position changes.
    pub fn frame(
        &mut self,
        mut poses: Vec<ResidentPose>,
        pointer: Option<(i32, i32)>,
        front: Option<&Framebuffer>,
        shelter: Option<&Framebuffer>,
    ) -> Vec<ResidentPose> {
        if let Some(g) = &self.grab {
            if let Some(idx) = poses.iter().position(|p| p.id == g.pose.id) {
                poses[idx] = g.pose.clone();
                if g.moved {
                    let mut held = poses.remove(idx);
                    held.x += g.delta.0;
                    held.y += g.delta.1;
                    held.behind = false;
                    poses.push(held);
                }
            } else {
                self.cancel();
            }
        }
        self.poses.clone_from(&poses);
        self.hover = pointer.and_then(|point| self.pick(point, front, shelter));
        let target = self.captured().or(self.hover);
        if let Some(p) = poses.iter_mut().find(|p| Some(p.id) == target) {
            let level = if self.grab.as_ref().is_some_and(|g| g.moved) {
                DragLight::Held
            } else {
                DragLight::Hover
            };
            self.light_pose(p, level);
        }
        poses
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn presentation_invalidates_on_position_light_sprite_and_occlusion_changes() {
        let mut poses = vec![pose(1, false), pose(2, true)];
        let frame = Presented {
            origin: (0, 0),
            light: DragLight::Off,
            poses: poses.clone(),
        };
        assert!(frame.matches((0, 0), DragLight::Off, &poses));
        assert!(!frame.matches((1, 0), DragLight::Off, &poses));
        assert!(!frame.matches((0, 0), DragLight::Hover, &poses));
        assert!(!frame.matches((0, 0), DragLight::Off, &poses[..1]));
        poses[0].behind = true;
        assert!(!frame.matches((0, 0), DragLight::Off, &poses));
        poses[0].behind = false;
        poses[0].x += 1;
        assert!(!frame.matches((0, 0), DragLight::Off, &poses));
        poses[0] = pose(1, false);
        assert!(!frame.matches((0, 0), DragLight::Off, &poses));
    }

    fn pose(id: usize, behind: bool) -> ResidentPose {
        ResidentPose {
            id,
            x: 4,
            y: 5,
            w: 2,
            h: 1,
            rgba: Rc::from([10, 20, 30, 255, 0, 0, 0, 0]),
            behind,
            pivot: (1., 1.),
            foot_x: 2.5,
        }
    }

    #[test]
    fn each_shelter_exposes_the_resident_at_the_door_but_masks_it_at_the_wall() {
        use crate::vivarium::{LayoutLoader, VivariumConfig, bake_prop_layers, habitat, inner_rect};

        let cfg = VivariumConfig {
            habitat: habitat::Habitat::Shelters,
            logical_w: habitat::logical_width(120),
            display_scale: 1.,
            backing_scale: 1.,
            ..Default::default()
        };
        let mut loader = LayoutLoader::preset(cfg.habitat);
        let cage = loader.cage(inner_rect(cfg.logical_w, cfg.logical_h));
        let (_, facade, front) = bake_prop_layers(&cfg, &cage, &loader.parts, true);
        let facade = facade.unwrap();
        let mut drag = ResidentDrag::default();
        let doors: Vec<_> = cage.placed.iter().filter_map(|p| p.shelter_door()).collect();
        assert_eq!(doors.len(), 3);
        for (x, sill) in doors {
            let (x, y) = (x.round() as i32, sill.round() as i32 - 30);
            // Probe the same opaque sprite pixel through the opening and behind the facade.
            let wall = (1..90)
                .flat_map(|dx| [x - dx, x + dx])
                .find(|&at| facade.rgba[4 * (y as usize * facade.w as usize + at as usize) + 3] >= 250)
                .expect("solid wall beside the opening");
            for (at, expected) in [(x, Some(7)), (wall, None)] {
                let pet = ResidentPose { x: at, y, ..pose(7, true) };
                drag.frame(vec![pet], Some((at, y)), front.as_ref(), Some(&facade));
                assert_eq!(drag.hover, expected, "shelter at {x}, pixel ({at}, {y})");
            }
        }
    }

    #[test]
    fn pick_respects_visible_pixels_and_the_compositor_order() {
        let mut drag = ResidentDrag::default();
        drag.frame(vec![pose(1, false), pose(2, true)], None, None, None);
        assert_eq!(drag.pick((4, 5), None, None), Some(1));
        assert_eq!(drag.pick((5, 5), None, None), None);
        let mut cover = Framebuffer {
            w: 12,
            h: 12,
            rgba: vec![0; 12 * 12 * 4],
        };
        cover.rgba[(5 * 12 + 4) * 4 + 3] = 255;
        assert_eq!(drag.pick((4, 5), Some(&cover), None), None);
        assert_eq!(drag.pick((4, 5), None, Some(&cover)), Some(1));
        drag.frame(vec![pose(2, true)], None, None, None);
        assert_eq!(drag.pick((4, 5), None, Some(&cover)), None);
    }

    #[test]
    fn capture_keeps_the_grab_offset_and_outlines_only_the_selected_pose() {
        let mut drag = ResidentDrag::default();
        let original = vec![pose(1, false), pose(2, true)];
        let frame = drag.frame(original.clone(), Some((4, 5)), None, None);
        assert!(frame[0].w > original[0].w);
        assert_eq!(drag.pick((5, 5), None, None), None);
        assert!(Rc::ptr_eq(&frame[1].rgba, &original[1].rgba));
        assert!(drag.begin(1, (4, 5)));
        drag.move_to(
            (14, 7),
            InnerRect {
                x: 0,
                y: 0,
                w: 20,
                h: 20,
            },
            2.,
            2.,
        );
        let held = drag
            .frame(original.clone(), None, None, None)
            .pop()
            .unwrap();
        let pad = crate::drag_light::padding(2, 1) as i32;
        assert_eq!((held.id, held.x + pad, held.y + pad), (1, 14, 7));
        assert_ne!(held.rgba, frame[0].rgba);
        assert!(Rc::ptr_eq(
            &held.rgba,
            &drag.frame(original, None, None, None).last().unwrap().rgba
        ));
        assert_eq!(drag.held_foot_x(2.), Some(7.5));
        drag.cancel();
        assert_eq!(drag.captured(), None);
    }

    #[test]
    fn a_drag_against_the_glass_lights_the_pet_without_moving_its_foot() {
        let mut drag = ResidentDrag::default();
        let original = vec![pose(1, false)];
        let inner = InnerRect { x: 4, y: 5, w: 20, h: 20 };
        drag.frame(original.clone(), None, None, None);
        assert!(drag.begin(1, (4, 5)));
        drag.move_to((4, 5), inner, 1., 1.);
        let hover = drag.frame(original.clone(), None, None, None);
        drag.move_to((3, 5), inner, 1., 1.);
        let held = drag.frame(original.clone(), None, None, None);
        assert_ne!(held[0].rgba, hover[0].rgba);
        assert_eq!(drag.held_foot_x(1.), Some(original[0].foot_x));
        assert_eq!(drag.pick((3, 5), None, None), None);
    }

    #[test]
    fn a_new_pivot_invalidates_the_ring_even_with_identical_pixels() {
        let mut drag = ResidentDrag::default();
        let mut original = pose(1, false);
        let mut first = original.clone();
        drag.light_pose(&mut first, DragLight::Held);
        original.pivot.0 += 1.;
        drag.light_pose(&mut original, DragLight::Held);
        assert!(!Rc::ptr_eq(&first.rgba, &original.rgba));
    }

    #[test]
    fn cancelling_a_drag_or_clicking_without_moving_keeps_the_original_foot() {
        let mut drag = ResidentDrag::default();
        let original = vec![pose(1, false)];
        drag.frame(original.clone(), None, None, None);
        assert!(drag.begin(1, (4, 5)));
        assert_eq!(drag.held_foot_x(1.5), Some(original[0].foot_x));
        drag.cancel();
        assert!(drag.begin(1, (4, 5)));
        drag.move_to(
            (500, -900),
            InnerRect {
                x: 0,
                y: 0,
                w: 20,
                h: 20,
            },
            1.,
            1.,
        );
        let held = drag.frame(original.clone(), None, None, None);
        let pad = crate::drag_light::padding(2, 1) as i32;
        assert_eq!((held[0].x + pad, held[0].y + pad), (18, 0));
        drag.cancel();
        let frame = drag.frame(original, None, None, None);
        assert_eq!((frame[0].x, frame[0].y), (4, 5));
        assert_eq!(drag.held_foot_x(1.), None);
    }
}
