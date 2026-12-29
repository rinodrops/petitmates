//! Illustrative, instantaneous surface heat, in cage coordinates. No physical calibration.
use super::{
    CageLayout, Framebuffer, InnerRect, PartCatalog, VivariumConfig,
    compose::over,
    edit::{self, PX_PER_CM},
    editor::Session,
    layout::{self, AssemblyConfig, PlacedInstance},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lamp {
    pub index: Option<usize>,
    pub origin: (f64, f64),
    pub aperture: f64,
    pub angle: u8,
    pub watts: u8,
}

pub fn sources(inner: InnerRect, cfg: &AssemblyConfig, placed: &[PlacedInstance]) -> Vec<Lamp> {
    let mut lights = Vec::new();
    let mut fixtures = placed
        .iter()
        .filter(|p| p.part_id == "basking_lamp")
        .peekable();
    if fixtures.peek().is_none()
        && let Some(offset) = cfg.basking_offset
    {
        // Legacy layouts stored an offset instead of a visible fixture.
        lights.push(Lamp {
            index: None,
            origin: (
                inner.x as f64 + (inner.w as f64 - offset).clamp(0., inner.w as f64),
                inner.y as f64,
            ),
            aperture: 32.,
            angle: layout::BEAM_DEFAULT,
            watts: layout::DEFAULT_WATTS,
        });
    }
    for p in fixtures.take(layout::MAX_LAMPS) {
        let watts = cfg.instances[p.index].watts;
        if watts == 0 {
            continue;
        }
        lights.push(Lamp {
            index: Some(p.index),
            origin: (p.pose.left + p.pose.sw * 0.5, p.pose.top + p.pose.sh),
            aperture: 0.34 * p.pose.sw,
            angle: p.beam_deg,
            watts,
        });
    }
    lights
}

impl Lamp {
    fn contribution(&self, x: f64, y: f64) -> f64 {
        let distance = (y - self.origin.1) / PX_PER_CM;
        if distance < 0. {
            return 0.;
        }
        let radius =
            self.aperture / PX_PER_CM + distance * (self.angle as f64 * 0.5).to_radians().tan();
        let dx = (x - self.origin.0) / PX_PER_CM / radius;
        self.watts as f64 * 0.189 * (14. / radius).powf(1.45) * (-1.65 * dx * dx).exp()
    }
}

fn temperature(lights: &[Lamp], x: f64, y: f64, wet: bool, night: bool) -> f64 {
    if wet {
        return if night { 23. } else { 25. };
    }
    if night {
        return 22.;
    }
    let heat: f64 = lights.iter().map(|lamp| lamp.contribution(x, y)).sum();
    24. + 34. * (heat / 34.).tanh()
}

fn tint(t: f64) -> [u8; 3] {
    const COLORS: [[f64; 3]; 6] = [
        [49., 49., 128.],
        [26., 116., 186.],
        [26., 198., 178.],
        [255., 218., 85.],
        [252., 100., 43.],
        [192., 32., 76.],
    ];
    let u = ((t - 20.) / 5.).clamp(0., 5.);
    let i = (u as usize).min(4);
    std::array::from_fn(|c| {
        (COLORS[i][c] + (u - i as f64) * (COLORS[i + 1][c] - COLORS[i][c])).round() as u8
    })
}

// During an unsaved terrain edit sample the new silhouettes, never rebuild the walk.
fn surface(cage: &CageLayout, parts: &PartCatalog, x: f64, changed: bool) -> f64 {
    let bottom = (cage.inner.y + cage.inner.h) as f64;
    let canopy = cage.trails.intersections(x).map(|(_, y)| y).fold(bottom, f64::min);
    if !changed {
        return cage.occupancy.skyline_y(x).unwrap_or(bottom).min(canopy);
    }
    let mut top = cage
        .preview_water_floor
        .as_ref()
        .and_then(|ys| ys.get((x - cage.inner.x as f64) as usize))
        .copied()
        .unwrap_or(bottom);
    if cage.bank.is_some()
        && cage.preview_water_floor.is_none()
        && let Some((part, pose)) = cage.bank.as_deref()
    {
        top = sample(part, *pose, x, top);
    }
    for p in &cage.placed {
        if let Some(part) = parts.get(&p.part_id).filter(|p| p.solid) {
            top = sample(part, p.pose, x, top);
        }
    }
    top.min(canopy)
}

fn sample(part: &layout::Part, pose: layout::Pose, x: f64, top: f64) -> f64 {
    let corners = edit::corners(pose);
    if corners.iter().all(|p| p.0 > x) || corners.iter().all(|p| p.0 < x) {
        return top;
    }
    let low = corners.iter().map(|p| p.1).fold(top, f64::min).floor() as i32;
    let high = corners
        .iter()
        .map(|p| p.1)
        .fold(f64::NEG_INFINITY, f64::max)
        .min(top)
        .ceil() as i32;
    for y in low..high {
        let (u, v) = pose.cage_to_part(x, y as f64 + 0.5);
        if u < 0. || v < 0. {
            continue;
        }
        let col = (u * part.img_w as f64 / part.dest_w as f64) as u32;
        let row = (v * part.img_h as f64 / part.dest_h as f64) as u32;
        if col < part.img_w
            && row < part.img_h
            && part.rgba[((row * part.img_w + col) * 4 + 3) as usize] > 96
        {
            return y as f64;
        }
    }
    top
}

impl Session {
    pub fn heat_readings(&self, parts: &PartCatalog) -> Vec<(usize, f64)> {
        let cage = &self.preview;
        let changed = self.changed_ground(parts);
        let mut readings: Vec<_> = cage
            .placed
            .iter()
            .filter(|p| p.part_id == "basking_lamp")
            .take(layout::MAX_LAMPS)
            .map(|p| {
                let x = p.pose.left + p.pose.sw / 2.;
                let y = surface(cage, parts, x, changed);
                (
                    x,
                    p.index,
                    temperature(&cage.lamps, x, y, cage.depth_at(x, y) > 0., self.night),
                )
            })
            .collect();
        readings.sort_by(|a, b| a.0.total_cmp(&b.0));
        readings
            .into_iter()
            .map(|(_, index, t)| (index, t))
            .collect()
    }

    // Cached with the static layers. Residents and water stay in front.
    pub fn paint_thermal(&self, fb: &mut Framebuffer, cfg: &VivariumConfig, parts: &PartCatalog) {
        if !self.thermal {
            return;
        }
        let cage = &self.preview;
        let inner = cage.inner;
        let changed = self.changed_ground(parts);
        let sx = fb.w as f64 / cfg.logical_w as f64;
        let sy = fb.h as f64 / cfg.logical_h as f64;
        let ambient = if self.night { 22. } else { 24. };
        let end = ((inner.y + inner.h) as f64 * sy) as u32;
        for col in inner.x..inner.x + inner.w {
            let x = col as f64 + 0.5;
            let floor = surface(cage, parts, x, changed);
            let wet = cage.depth_at(x, floor) > 0.;
            let y = if wet { cage.waterline } else { floor };
            let t = temperature(&cage.lamps, x, y, wet, self.night);
            let left = (col as f64 * sx).round() as u32;
            let right = ((col + 1) as f64 * sx).round() as u32;
            let start = ((y - 2.).max(inner.y as f64) * sy) as u32;
            for row in start..end {
                let depth = (row as f64 / sy - y) / (11.6 * PX_PER_CM);
                let [r, g, b] = tint(if wet {
                    t
                } else {
                    ambient + (t - ambient) * (-3.1 * depth * depth).exp()
                });
                for px in left..right {
                    over(fb, px, row, r, g, b, if depth < 0.035 { 244 } else { 176 });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overlapping_lamps_add_heat_without_heating_the_pool_or_night() {
        let lamp = Lamp {
            index: None,
            origin: (100., 50.),
            aperture: 35.,
            angle: 50,
            watts: 50,
        };
        let pair = [lamp, lamp];
        let one = temperature(&pair[..1], 100., 200., false, false);
        let both = temperature(&pair, 100., 200., false, false);
        assert!(both > one && one > 24. && both < 58.);
        assert_eq!(temperature(&pair, 100., 200., true, false), 25.);
        assert_eq!(temperature(&pair, 100., 200., false, true), 22.);
        assert_eq!(temperature(&pair, 100., 0., false, false), 24.);
        assert_eq!(temperature(&[], 100., 200., false, false), 24.);
        assert_eq!(tint(45.), tint(80.));
    }
}
