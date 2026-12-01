//! Behaviors that depend on the reachable sand, branches, and shoreline.

use super::CageLayout;
use crate::behavior::Dir;
use rand::Rng;

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Habitat {
    #[default]
    Dry,
    Pond,
}

impl Habitat {
    pub fn filename(self) -> &'static str {
        match self {
            Self::Dry => "dry.toml",
            Self::Pond => "pond.toml",
        }
    }

    pub fn builtin(self) -> &'static str {
        match self {
            Self::Dry => include_str!("../../assets/vivarium/dry.toml"),
            Self::Pond => include_str!("../../assets/vivarium/pond.toml"),
        }
    }
}

// Source sprite is 381 px tall. The nostril lies near the top at this body scale.
const BREATH_DEPTH: f64 = 105.0;

/// The nominal outer width is 960 logical pixels for a 90 cm enclosure.
pub fn logical_width(cm: u32) -> u32 {
    cm * 32 / 3
}

/// Reference widths at a native sprite width of 512, before display zoom.
pub fn body_size(species: &str) -> u32 {
    match species {
        "bearded_dragon" => 340,
        "pond_turtle" => 150,
        _ => 165,
    }
}

#[derive(Debug, Default, PartialEq, Clone, Copy)]
enum Activity {
    #[default]
    Rest,
    Bask,
    Cool,
    Breathe,
    Hide,
}

#[derive(Default)]
pub struct Resident {
    activity: Activity,
    target: Option<f64>,
    remaining: f64,
    elapsed: f64,
    breaths: u8,
    walking: bool,
    warming: f64,
}

impl Resident {
    pub fn sprite(&self, facing: Dir) -> crate::sprite_map::SpriteRef {
        let name = if self.walking {
            ["s-walk-0", "s-walk-1", "s-walk-2", "s-walk-1"][(self.elapsed * 5.0) as usize % 4]
        } else {
            match self.activity {
                Activity::Breathe => "s-stand-up",
                Activity::Bask | Activity::Cool if self.warming > 0.68 => "s-stand",
                Activity::Bask => "s-sit",
                Activity::Hide => "s-lie-sleep",
                _ => "s-lie",
            }
        };
        crate::sprite_map::SpriteRef {
            name: name.into(),
            mirror: facing == Dir::Right,
        }
    }

    pub fn tick(
        &mut self,
        species: &str,
        cage: &CageLayout,
        x: &mut f64,
        y: &mut f64,
        facing: &mut Dir,
        dt: f64,
        daylight: bool,
        rng: &mut impl Rng,
    ) {
        self.elapsed += dt;
        if self.target.is_none() {
            self.activity = match (species, self.activity) {
                ("pond_turtle", Activity::Rest)
                    if cage.waterline < (cage.inner.y + cage.inner.h) as f64
                        && self.breaths < 2 =>
                {
                    Activity::Breathe
                }
                ("pond_turtle", Activity::Breathe) => {
                    self.breaths += 1;
                    Activity::Rest
                }
                ("pond_turtle", Activity::Rest) => {
                    self.breaths = 0;
                    Activity::Bask
                }
                ("pond_turtle", _) => Activity::Rest,
                ("leopard_gecko", Activity::Hide) if !daylight => Activity::Cool,
                ("leopard_gecko", _) => Activity::Hide,
                (_, Activity::Bask) => Activity::Cool,
                _ => Activity::Bask,
            };
            self.target = Some(self.destination(species, cage, *x));
            self.remaining = match (species, self.activity) {
                (_, Activity::Breathe) => rng.random_range(1.3..2.4),
                ("bearded_dragon", Activity::Bask) => rng.random_range(17.0..28.0),
                ("pond_turtle", Activity::Bask) => rng.random_range(4.0..8.0),
                (_, Activity::Hide) => rng.random_range(14.0..28.0),
                _ => rng.random_range(5.0..11.0),
            };
        }
        let distance = self.target.unwrap_or(*x) - *x;
        self.walking = distance.abs() > 1.0;
        if self.walking {
            *facing = if distance > 0.0 {
                Dir::Right
            } else {
                Dir::Left
            };
            let speed = if species == "pond_turtle" { 31.0 } else { 44.0 };
            *x += distance.signum() * distance.abs().min(speed * dt);
        } else {
            *x += distance;
            self.remaining -= dt;
            if self.remaining <= 0.0 {
                self.target = None;
            }
        }
        if species == "bearded_dragon" {
            let near_heat = cage.basking_x.is_some_and(|lamp| (*x - lamp).abs() < 92.0);
            let rate = if near_heat {
                0.065
            } else if self.walking {
                // Carry basking heat to the shade before settling and closing the mouth.
                -0.007
            } else {
                -0.11
            };
            self.warming = (self.warming + rate * dt).clamp(0.0, 1.0);
        }
        if let Some(surface) = cage.occupancy.skyline_y(*x) {
            *y = surface;
        }
    }

    fn destination(&self, species: &str, cage: &CageLayout, x: f64) -> f64 {
        let heat = cage.basking_x.unwrap_or(cage.inner.x as f64);
        let hide = cage
            .placed
            .iter()
            .find(|p| p.part_id == "stone_hide")
            .map(|p| p.pose.left + p.pose.sw * 0.42);
        let score = |at: f64, floor: f64| {
            match self.activity {
                Activity::Bask => (at - heat).abs() + (floor - cage.waterline).max(0.0) * 6.0,
                Activity::Cool => -(at - heat).abs(),
                Activity::Hide => (at - hide.unwrap_or(cage.inner.x as f64)).abs(),
                // The nose on the extended-neck sprite is about 108 logical pixels above its feet.
                Activity::Breathe => {
                    (floor - cage.waterline - BREATH_DEPTH).abs() * 8.0 + (at - x).abs() * 0.05
                }
                Activity::Rest => -(floor - cage.waterline) + (at - x).abs() * 0.012,
            }
        };
        let margin = (body_size(species) as f64 * 0.46).min(cage.inner.w as f64 * 0.45);
        let lo = cage.inner.x as f64 + margin;
        let hi = (cage.inner.x + cage.inner.w) as f64 - margin;
        let start = x.clamp(lo, hi);
        let Some(y) = cage.occupancy.skyline_y(start) else {
            return start;
        };
        let mut best = (start, score(start, y));
        for dir in [-1.0, 1.0] {
            let mut at = start;
            let mut last_y = y;
            loop {
                at += dir;
                if at < lo || at > hi {
                    break;
                }
                let Some(floor) = cage.occupancy.skyline_y(at) else {
                    break;
                };
                if (floor - last_y).abs() > 12.0 {
                    break;
                }
                if species != "pond_turtle" && floor > cage.waterline + 1.0 {
                    break;
                }
                last_y = floor;
                let cost = score(at, floor);
                if cost < best.1 {
                    best = (at, cost);
                }
            }
        }
        best.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vivarium::{LayoutLoader, inner_rect};
    use rand::SeedableRng;
    use std::rc::Rc;

    #[test]
    fn sand_covers_every_width_and_layout_is_shared_between_ticks() {
        let mut loader = LayoutLoader::load(Habitat::Dry);
        let mut previous = None;
        for cm in [45, 60, 90, 120] {
            let inner = inner_rect(logical_width(cm), 640);
            let cage = loader.cage(inner);
            assert!(Rc::ptr_eq(&cage, &loader.cage(inner)));
            if let Some(old) = previous {
                assert!(!Rc::ptr_eq(&old, &cage));
            }
            for x in inner.x..inner.x + inner.w {
                assert!(
                    cage.occupancy.skyline_y(x as f64).is_some(),
                    "gap at {x} in {cm} cm"
                );
            }
            previous = Some(cage);
        }
    }

    #[test]
    fn dragon_reaches_the_lit_perch_and_returns_to_shade() {
        let mut loader = LayoutLoader::load(Habitat::Dry);
        let cage = loader.cage(inner_rect(logical_width(120), 640));
        let (mut x, mut y) = (685.0, 0.0);
        let mut facing = Dir::Left;
        let mut resident = Resident::default();
        let mut rng = rand::rngs::SmallRng::seed_from_u64(42);
        let heat = cage.basking_x.unwrap();
        let mut basked = false;
        for _ in 0..3000 {
            resident.tick(
                "bearded_dragon",
                &cage,
                &mut x,
                &mut y,
                &mut facing,
                0.05,
                true,
                &mut rng,
            );
            if !resident.walking
                && (x - heat).abs() < 50.0
                && y < 550.0
                && resident.sprite(facing).name == "s-stand"
            {
                basked = true;
            }
            if basked
                && !resident.walking
                && x < heat - 240.0
                && resident.sprite(facing).name == "s-stand"
            {
                return;
            }
        }
        panic!("dragon did not complete a bask and retreat at x={x}, y={y}");
    }

    #[test]
    fn turtle_breathes_from_a_submerged_foothold_and_hauls_out() {
        let mut loader = LayoutLoader::load(Habitat::Pond);
        let cage = loader.cage(inner_rect(logical_width(90), 640));
        let (mut x, mut y) = (340.0, 0.0);
        let mut facing = Dir::Left;
        let mut resident = Resident::default();
        let mut rng = rand::rngs::SmallRng::seed_from_u64(99);
        let mut breathed = false;
        for _ in 0..4000 {
            resident.tick(
                "pond_turtle",
                &cage,
                &mut x,
                &mut y,
                &mut facing,
                0.05,
                true,
                &mut rng,
            );
            if !resident.walking && resident.activity == Activity::Breathe {
                assert!(
                    (y - cage.waterline - BREATH_DEPTH).abs() < 3.0,
                    "nose at {}, x={}, goal={:?}",
                    y - BREATH_DEPTH,
                    x,
                    resident.target
                );
                breathed = true;
            }
            if breathed
                && !resident.walking
                && resident.activity == Activity::Bask
                && y < cage.waterline
            {
                return;
            }
        }
        panic!("turtle did not complete a breath and haul-out at x={x}, y={y}");
    }
}
