//! A continuous sand bank and stone landing, measured from the ramp-side wall.
//! Width changes consume pool floor, never the ramp's incline.
use super::InnerRect;
use super::edit::PX_PER_CM;
use super::layout::{BankSpec, Instance, Part};

pub const RUN: f64 = 19.4;
const RISE: f64 = 9.2;
const POOL: f64 = 12.;
pub const MIN: [f64; 5] = [6., 8., 32., 9., 9.];
const MAX: [f64; 5] = [34., 25., 55., 25., 15.];

#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct SandRamp {
    pub sand_cm: f64,
    pub flat_cm: f64,
    pub bank_cm: f64,
    pub run_cm: f64,
    pub rise_cm: f64,
    // Keep the free-standing ramp intact when switching back to one bank.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ramp_group: Option<u64>,
    pub previous_depth_px: f64,
}

impl SandRamp {
    pub fn available(inner: InnerRect) -> bool {
        inner.w as f64 >= (MIN[..4].iter().sum::<f64>() + RUN + POOL) * PX_PER_CM
    }

    pub fn new(inner: InnerRect, ramp_group: Option<u64>, previous_depth_px: f64) -> Option<Self> {
        if !Self::available(inner) {
            return None;
        }
        let mut s = Self {
            sand_cm: 12.,
            flat_cm: 10.,
            bank_cm: 45.,
            run_cm: 15.,
            rise_cm: 11.,
            ramp_group,
            previous_depth_px,
        };
        for k in [2, 3, 0, 1] {
            s.set(inner, k, s.values()[k]);
        }
        Some(s)
    }

    pub fn values(&self) -> [f64; 5] {
        [
            self.sand_cm,
            self.flat_cm,
            self.bank_cm,
            self.run_cm,
            self.rise_cm,
        ]
    }

    pub fn valid(&self) -> bool {
        self.values()
            .into_iter()
            .enumerate()
            .all(|(i, v)| (MIN[i]..=MAX[i]).contains(&v))
            && (0.0..=4000.).contains(&self.previous_depth_px)
    }

    pub fn required_width(&self) -> f64 {
        (self.sand_cm + self.flat_cm + RUN + self.bank_cm + self.run_cm + POOL) * PX_PER_CM
    }

    pub fn floor_cm(&self, inner: InnerRect) -> f64 {
        POOL + (inner.w as f64 - self.required_width()) / PX_PER_CM
    }

    pub fn limits(&self, inner: InnerRect) -> [f64; 5] {
        let free = self.floor_cm(inner) - POOL;
        let mut max = MAX;
        for (i, hi) in max[..4].iter_mut().enumerate() {
            *hi = hi
                .min(((self.values()[i] + free) * 10. + 1e-6).floor() / 10.)
                .max(MIN[i]);
        }
        max
    }

    pub fn set(&mut self, inner: InnerRect, k: usize, value: f64) {
        let hi = self.limits(inner)[k];
        let v = ((value * 10.).round() / 10.).clamp(MIN[k], hi);
        match k {
            0 => self.sand_cm = v,
            1 => self.flat_cm = v,
            2 => self.bank_cm = v,
            3 => self.run_cm = v,
            4 => self.rise_cm = v,
            _ => unreachable!(),
        }
    }

    pub fn crest(&self) -> f64 {
        (self.sand_cm + self.flat_cm) * PX_PER_CM
    }
    fn toe(&self) -> f64 {
        self.crest() + RUN * PX_PER_CM
    }
    fn opposite_toe(&self, w: f64) -> f64 {
        w - (self.bank_cm + self.run_cm) * PX_PER_CM
    }

    pub fn pool(&self, w: f64) -> std::ops::Range<f64> {
        self.crest()..w - self.bank_cm * PX_PER_CM
    }

    pub fn targets(&self, w: f64) -> (f64, f64) {
        let landing = (self.sand_cm + self.flat_cm / 2.) * PX_PER_CM;
        (landing, (self.toe() + self.opposite_toe(w)) / 2.)
    }

    fn height(&self, x: f64, w: f64) -> f64 {
        if x <= self.toe() {
            return RISE * PX_PER_CM * ((self.toe() - x) / (RUN * PX_PER_CM)).min(1.);
        }
        let t = ((x - self.opposite_toe(w)) / (self.run_cm * PX_PER_CM)).clamp(0., 1.);
        // Round off the upper shoulder early so the preset slate is
        // supported all the way to its leading edge.
        self.rise_cm * PX_PER_CM * (1. - (1. - t).powi(4))
    }

    // The source sprite rises to a shelf at 68% of its width. Sample that
    // incline at a fixed scale and stretch only the flat section. Blend the
    // stone into sand along a short diagonal seam.
    pub fn stone_column(&self, x: f64, art: &Part) -> Option<StoneColumn> {
        let offset = x - self.sand_cm * PX_PER_CM;
        if offset < 0. || x >= self.toe() {
            return None;
        }
        let u = if x < self.crest() {
            1. - 0.32 * offset / (self.flat_cm * PX_PER_CM)
        } else {
            0.68 * (self.toe() - x) / (RUN * PX_PER_CM)
        };
        let col = ((u * art.img_w as f64) as u32).min(art.img_w - 1);
        let top =
            (0..art.img_h).find(|&j| art.rgba[((j * art.img_w + col) * 4 + 3) as usize] > 96)?;
        Some(StoneColumn { col, top, offset })
    }
}

pub struct StoneColumn {
    col: u32,
    top: u32,
    offset: f64,
}
impl StoneColumn {
    pub fn blend(&self, art: &Part, depth: f64, out: &mut [u8]) {
        let row = self.top + (depth * art.img_h as f64 / (RISE * PX_PER_CM)) as u32;
        if row >= art.img_h {
            return;
        }
        let a = ((row * art.img_w + self.col) * 4) as usize;
        let pixel = &art.rgba[a..a + 4];
        let mix = ((self.offset - depth * 0.25) / 6.).clamp(0., 1.) * pixel[3] as f64 / 255.;
        for (dst, src) in out[..3].iter_mut().zip(pixel) {
            *dst = (*dst as f64 * (1. - mix) + *src as f64 * mix).round() as u8;
        }
        out[3] = out[3].max((mix * 255.) as u8);
    }
}

impl BankSpec {
    pub fn height_at(&self, x: f64, w: f64) -> f64 {
        let f = self.from_pool_side(x / w);
        if let Some(s) = &self.sand_ramp {
            return s.height(f * w, w);
        }
        let t = ((f - self.start_fraction)
            / (self.crest_fraction - self.start_fraction).max(1. / w))
        .clamp(0., 1.);
        self.rise_px as f64 * t * t * (3. - 2. * t)
    }
    pub fn linked(&self, inst: &Instance) -> bool {
        inst.part == "shore_ramp"
            && inst.group.is_some()
            && self
                .sand_ramp
                .as_ref()
                .is_some_and(|s| s.ramp_group == inst.group)
    }
    pub fn max_rise(&self) -> u32 {
        self.sand_ramp.as_ref().map_or(self.rise_px, |s| {
            (s.rise_cm.max(RISE) * PX_PER_CM).ceil() as u32
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vivarium::{habitat::logical_width, inner_rect};

    #[test]
    fn banks_reserve_the_pool_even_at_minimum_width() {
        let inner = |cm| inner_rect(logical_width(cm), 480);
        for cm in [45, 60] {
            assert!(SandRamp::new(inner(cm), None, 98.).is_none());
        }
        for cm in [90, 120] {
            let mut shore = SandRamp::new(inner(cm), None, 98.).unwrap();
            assert!(shore.valid());
            for i in 0..5 {
                shore.set(inner(cm), i, 99.);
                assert!(shore.floor_cm(inner(cm)) >= POOL - 1e-6);
                assert!(shore.valid());
            }
            shore.flat_cm = f64::NAN;
            assert!(!shore.valid());
        }
    }
}
