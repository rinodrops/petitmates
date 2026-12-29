//! One captured pet, with the source affiliation retained until mouse-up.
use super::{
    Affiliation, CageLayout, Framebuffer, VivariumConfig, drag::ResidentPose, habitat, inner_rect,
    mate_dest_size, sprites::CageSprites,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Destination {
    Desktop,
    Cage(Option<(f64, f64)>),
}

#[derive(Clone, Copy)]
pub struct Transfer {
    pub id: usize,
    pub source: Affiliation,
    pub anchor: (f64, f64),
    pub destination: Destination,
    pub moved: bool,
    point: (f64, f64),
}

impl Transfer {
    pub fn new(id: usize, source: Affiliation, anchor: (f64, f64)) -> Self {
        Self {
            id,
            source,
            anchor,
            point: (0., 0.),
            moved: false,
            destination: match source {
                Affiliation::Desktop => Destination::Desktop,
                Affiliation::Vivarium => Destination::Cage(None),
            },
        }
    }

    pub fn update(
        &mut self,
        cfg: &VivariumConfig,
        layout: &CageLayout,
        species: &str,
        point: (f64, f64),
        visible: bool,
        preferred_x: f64,
    ) {
        self.point = point;
        self.moved = true;
        self.destination = if cage_side(cfg, point, visible, self.source) {
            let perch = layout.trails.nearby(species, preferred_x, point.1)
                .map(|p| layout.trails.point(p.center)).map(|p| (p.0,p.1));
            Destination::Cage(perch.or_else(|| habitat::foothold(layout, species, preferred_x)))
        } else {
            Destination::Desktop
        };
    }

    pub fn inside(&self) -> bool {
        matches!(self.destination, Destination::Cage(_))
    }

    pub fn origin_at(&self, pointer: (f64, f64), size: (f64, f64)) -> (f64, f64) {
        (
            pointer.0 - self.anchor.0 * size.0,
            pointer.1 - self.anchor.1 * size.1,
        )
    }

    /// An incoming pet is drawn by the cage compositor at resident scale.
    pub fn incoming(
        &self,
        cfg: &VivariumConfig,
        species: &str,
        sprites: &CageSprites,
        canonical: f64,
        name: &str,
        mirror: bool,
    ) -> Option<ResidentPose> {
        if self.source != Affiliation::Desktop || !self.inside() || !self.moved {
            return None;
        }
        let (nw, nh) = sprites.native_size(name);
        let (w, h) = mate_dest_size(
            nw,
            nh,
            habitat::body_size(species),
            canonical,
            cfg.display_scale,
            cfg.backing_scale,
        );
        let (w, h, rgba, fx, fy) = sprites.cage_rgba(name, mirror, w, h, super::AngleId::Flat)?;
        let (pw, ph) = cfg.pixel_size();
        let pointer = (
            self.point.0 * pw as f64 / cfg.logical_w as f64,
            self.point.1 * ph as f64 / cfg.logical_h as f64,
        );
        let (x, y) = self.origin_at(pointer, (w as f64, h as f64));
        Some(ResidentPose {
            id: self.id,
            x: x.round() as i32,
            y: y.round() as i32,
            w,
            h,
            rgba,
            behind: false,
            pivot: (fx, fy),
            foot_x: self.point.0,
        })
    }

    pub fn mark_foothold(&self, fb: &mut Framebuffer, cfg: &VivariumConfig) {
        let Destination::Cage(Some((x, y))) = self.destination else {
            return;
        };
        if !self.moved {
            return;
        }
        let sx = fb.w as f64 / cfg.logical_w as f64;
        let sy = fb.h as f64 / cfg.logical_h as f64;
        let (cx, cy) = (x * sx, (y + 2.) * sy);
        let (rx, ry) = ((12. * sx).max(3.), (3. * sy).max(1.5));
        for py in ((cy - ry).floor() as u32)..((cy + ry).ceil() as u32).min(fb.h) {
            for px in ((cx - rx).floor() as u32)..((cx + rx).ceil() as u32).min(fb.w) {
                let radius = ((f64::from(px) + 0.5 - cx) / rx).powi(2)
                    + ((f64::from(py) + 0.5 - cy) / ry).powi(2);
                if radius <= 1.0 {
                    let i = ((py * fb.w + px) * 4) as usize;
                    let color = if radius < 0.55 {
                        [240, 255, 241, 245]
                    } else {
                        [52, 111, 107, 230]
                    };
                    fb.rgba[i..i + 4].copy_from_slice(&color);
                }
            }
        }
    }
}

fn cage_side(cfg: &VivariumConfig, (x, y): (f64, f64), visible: bool, source: Affiliation) -> bool {
    if !visible || x < 0. || y < 0. || x >= cfg.logical_w as f64 || y >= cfg.logical_h as f64 {
        return false;
    }
    let r = inner_rect(cfg.logical_w, cfg.logical_h);
    source == Affiliation::Vivarium
        || (x >= r.x as f64 && y >= r.y as f64 && x < (r.x + r.w) as f64 && y < (r.y + r.h) as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rim_retains_source_and_covered_glass_is_not_a_target() {
        let cfg = VivariumConfig::default();
        for source in [Affiliation::Desktop, Affiliation::Vivarium] {
            assert_eq!(
                cage_side(&cfg, (2., 52.), true, source),
                source == Affiliation::Vivarium
            );
            assert!(cage_side(&cfg, (65., 52.), true, source));
            assert!(!cage_side(&cfg, (65., 52.), false, source));
            assert!(!cage_side(&cfg, (-1., 52.), true, source));
        }
    }

    #[test]
    fn crossing_back_recomputes_the_species_foothold_without_changing_the_source() {
        let cfg = VivariumConfig {
            logical_w: habitat::logical_width(120),
            logical_h: 416,
            ..Default::default()
        };
        let mut loader = super::super::LayoutLoader::preset(habitat::Habitat::Pond);
        let layout = loader.cage(inner_rect(cfg.logical_w, cfg.logical_h));
        let water = (0.32 * f64::from(cfg.logical_w), 240.);
        let mut no_floor = (*layout).clone();
        no_floor.occupancy = super::super::occupancy::Occupancy::empty().into();
        for (species, wet) in [("pond_turtle", true), ("bearded_dragon", false)] {
            let mut carry = Transfer::new(7, Affiliation::Desktop, (0.3, 0.7));
            for visible in [true, false, true] {
                carry.update(&cfg, &layout, species, water, visible, water.0);
                if visible {
                    let Destination::Cage(Some((x, y))) = carry.destination else {
                        panic!("missing foothold")
                    };
                    assert_eq!(layout.depth_at(x, y) > 1., wet);
                } else {
                    assert_eq!(carry.destination, Destination::Desktop);
                }
                assert_eq!(carry.source, Affiliation::Desktop);
            }
            carry.update(&cfg, &no_floor, species, water, true, water.0);
            assert_eq!(carry.destination, Destination::Cage(None));
            for dpi in [1., 1.5, 2.] {
                let origin = carry.origin_at((500., 300.), (100. * dpi, 80. * dpi));
                assert_eq!(origin, (500. - 30. * dpi, 300. - 56. * dpi));
            }
        }
    }
}
