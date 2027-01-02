//! Behaviors that depend on the reachable sand, branches, and shoreline.

use super::CageLayout;
use crate::behavior::Dir;
use rand::{Rng, seq::IndexedRandom};

mod climbing;

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Habitat {
    #[default]
    Dry,
    Pond,
    Shelters,
    Branches,
}

impl Habitat {
    pub fn filename(self) -> &'static str {
        match self {
            Self::Dry => "dry.toml",
            Self::Pond => "pond.toml",
            Self::Shelters => "shelters.toml",
            Self::Branches => "branches.toml",
        }
    }

    pub fn starter(self, height_cm: u32) -> &'static str {
        if self == Self::Branches && height_cm >= 60 {
            concat!(
                include_str!("../../assets/vivarium/branches.toml"),
                "\n",
                include_str!("../../assets/vivarium/canopy.toml")
            )
        } else {
            self.builtin()
        }
    }

    pub fn builtin(self) -> &'static str {
        match self {
            Self::Dry => include_str!("../../assets/vivarium/dry.toml"),
            Self::Pond => include_str!("../../assets/vivarium/pond.toml"),
            Self::Branches => include_str!("../../assets/vivarium/branches.toml"),
            Self::Shelters => include_str!("../../assets/vivarium/shelters.toml"),
        }
    }
}

// The approved 656 x 386 pose raises the nostril to (75, 66).
// Keep the water between the raised nostril and the eye.
const TURTLE_SIZE: u32 = 120;
const BREATH_DEPTH: f64 = (386.0 - 68.0) * TURTLE_SIZE as f64 / 512.0;

const NOSE_OFFSET: f64 = (328.0 - 75.0) * TURTLE_SIZE as f64 / 512.0;

fn nose_fits_in_pool(cage: &CageLayout, x: f64) -> bool {
    cage.water_bounds.contains(&(x - NOSE_OFFSET)) && cage.water_bounds.contains(&(x + NOSE_OFFSET))
}

/// The nominal outer width is 960 logical pixels for a 90 cm enclosure.
pub fn logical_width(cm: u32) -> u32 {
    cm.saturating_mul(32) / 3
}

/// Reference widths at a native sprite width of 512, before display zoom.
pub fn body_size(species: &str) -> u32 {
    match species {
        "bearded_dragon" => 152,
        "pond_turtle" => TURTLE_SIZE,
        _ => 108,
    }
}

/// Largest side-view pose used in each habitat cycle, in original sprite pixels.
pub fn clearance(species: &str, inner_width: u32) -> (f64, f64) {
    let (w, h) = match species {
        "bearded_dragon" => (700.0, 440.0),
        "pond_turtle" => (625.0, 349.0),
        _ => (664.0, 329.0),
    };
    let scale = body_size(species) as f64 / 512.0;
    ((w * scale * 0.5 + 2.0).min(inner_width as f64 * 0.49), h * scale + 2.0)
}

/// Find the closest foothold with room for a resting or standing animal after placement or resize.
pub fn foothold(cage: &CageLayout, species: &str, preferred: f64) -> Option<(f64, f64)> {
    let (margin, height) = clearance(species, cage.inner.w);
    let lo = (cage.inner.x as f64 + margin).ceil() as u32;
    let hi = ((cage.inner.x + cage.inner.w) as f64 - margin).floor() as u32;
    (lo..=hi)
        .filter_map(|column| {
            let x = column as f64;
            let y = cage.occupancy.skyline_y(x)?;
            let dry = species == "pond_turtle" || cage.depth_at(x, y) <= 1.0;
            (dry && y >= cage.inner.y as f64 + height).then_some((x, y))
        })
        .min_by(|(a, _), (b, _)| (a - preferred).abs().total_cmp(&(b - preferred).abs()))
}

#[derive(Debug, Default, PartialEq, Clone, Copy)]
enum Activity {
    #[default]
    Rest,
    Bask,
    Cool,
    Breathe,
    Hide,
    Sleep,
    Stir,
}

#[derive(Default)]
pub struct Resident {
    pub(crate) effects: super::personality::Effects,
    last_lamp: Option<f64>,
    activity: Activity,
    target: Option<f64>,
    remaining: f64,
    elapsed: f64,
    daylight: Option<bool>,
    breaths: u8,
    last_landing: Option<f64>,
    walking: bool,
    gait: crate::gait::Gait,
    pub(crate) distance_driven: bool,
    warming: f64,
    shelter_depth: f64,
    shelter_rise: f64,
    visited_shelters: Vec<usize>,
    climb: Option<climbing::Trip>,
    last_perch: Option<usize>,
}

impl Resident {
    pub(crate) fn between_moves(&self) -> bool {
        !self.walking && self.climb.is_none()
    }

    pub fn dragon_motion(&mut self, enabled: bool) {
        self.gait.dragon = enabled;
    }

    pub fn turtle_motion(&mut self, enabled: bool) {
        self.gait.turtle = enabled;
    }

    pub fn grip_x(&self, width: u32, mirror: bool) -> Option<f64> {
        self.climb.as_ref()?.grip_x(width, mirror)
    }

    pub fn gesture_ready(&self, species: &str, cage: &CageLayout, x: f64, y: f64, daylight: bool) -> bool {
        if self.walking || self.climb.is_some() || self.shelter_depth > 0.
            || self.target.is_none() || self.remaining <= 0.
            || !matches!(self.activity, Activity::Rest | Activity::Cool | Activity::Bask)
            || (species != "leopard_gecko" && !daylight) || cage.depth_at(x, y) > 1.
        {
            return false;
        }
        let reach = body_size(species) as f64 * 0.36;
        let margin = if species == "bearded_dragon" { 155. } else { 80. };
        let inner = cage.inner;
        x >= inner.x as f64 + margin && x <= (inner.x + inner.w) as f64 - margin
            && [x-reach, x+reach].into_iter().all(|px| {
                cage.occupancy.skyline_y(px).is_some_and(|floor| {
                    (floor-y).abs() <= 12. && cage.depth_at(px, floor) <= 1.
                })
            })
    }

    pub fn behind_shelter(&self) -> bool {
        self.shelter_depth >= 0.5
    }

    pub fn drawing_foot(&self, cage: &CageLayout, x: f64, y: f64, facing: Dir, time: f64) -> f64 {
        // A rising bank must not bury paused residents while the old walk
        // surface is still cached. The final foothold is resolved on apply.
        let y = cage.preview_water_floor.as_ref()
            .and_then(|ys| ys.get((x - cage.inner.x as f64) as usize))
            .map_or(y, |ground| y.min(*ground));
        if let Some(foot) = self.climb.as_ref().and_then(|trip| trip.grip_foot(cage, x, y)) {
            return foot;
        }
        if self.walking || self.activity != Activity::Breathe {
            // The skyline follows the rear silhouette. Set the feet just inside
            // the painted top face of the sand, branch or bank.
            return y + 5.0 - self.shelter_rise * self.shelter_depth;
        }
        // Reflect the nose around the body pivot.
        let nose_x = if facing == Dir::Right {
            x + NOSE_OFFSET
        } else {
            x - NOSE_OFFSET
        };
        (cage.water_surface(nose_x, time) + BREATH_DEPTH).clamp(y - 7.0, y + 7.0)
    }

    pub fn walking_angle(&self, cage: &CageLayout, x: f64) -> super::AngleId {
        if let Some(trip) = &self.climb && let Some(angle) = trip.angle() {
            return angle;
        }
        if self.walking {
            if let (Some(left), Some(right)) = (
                cage.occupancy.skyline_y(x - 20.0),
                cage.occupancy.skyline_y(x + 20.0),
            ) {
                // Sample across the feet so individual grains do not tilt the animal.
                if right - left > 8.0 {
                    return super::AngleId::Fall20;
                }
                if left - right > 8.0 {
                    return super::AngleId::Rise20;
                }
            }
        }
        super::AngleId::Flat
    }

    pub fn resting_pose(&self) -> &'static str {
        match self.activity {
            Activity::Breathe => "s-breathe",
            Activity::Sleep => "s-lie-sleep",
            Activity::Bask | Activity::Cool if self.warming > 0.68 => "s-stand",
            Activity::Bask => "s-sit",
            Activity::Hide if self.shelter_depth == 1.0 && self.target.is_some() => "s-lie-sleep",
            _ => "s-lie",
        }
    }

    pub fn sprite(&self, facing: Dir, walk: Option<&crate::manifest::AnimationDef>) -> crate::sprite_map::SpriteRef {
        if let Some(trip) = &self.climb && let Some(sprite) = trip.sprite(facing, self.elapsed, self.warming) {
            return sprite;
        }
        if self.walking {
            let tick = if let Some(anim) = walk.filter(|a| a.distance_driven()) {
                if let Some(pose) = self.gait.posture(facing) { return pose; }
                self.gait.tick(anim)
            } else {
                (self.elapsed * 5.0) as usize
            };
            return crate::sprite_map::walk_sprite(tick, facing, walk);
        }
        if self.climb.is_none() && matches!(self.activity, Activity::Rest | Activity::Bask | Activity::Cool)
            && let Some(pose) = self.gait.rest_pose(facing, self.resting_pose() == "s-lie", self.elapsed)
        {
            return pose;
        }
        let name = self.resting_pose();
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
        if self.daylight.is_none() && !cage.trails.perches.is_empty() {
            self.resume_perch(cage, species, *x, *y, daylight);
        }
        if self.climb.is_some() {
            self.advance_climb(species, cage, x, y, facing, dt, daylight);
            return;
        }
        // Let each pet finish its current step, doorway or breath at its own pace.
        if self.daylight.replace(daylight).is_some_and(|old| old != daylight)
            && self.activity != Activity::Breathe
        {
            self.remaining = self.remaining.min(rng.random_range(1.5..5.0));
        }
        // Finish stepping out through the doorway before starting lateral travel.
        if self.target.is_none() && self.shelter_depth > 0.0 {
            self.shelter_depth = (self.shelter_depth - dt / 0.8).max(0.0);
            return;
        }
        if self.target.is_none() {
            let submerged = species == "pond_turtle" && cage.occupancy.skyline_y(*x)
                .is_some_and(|floor| cage.depth_at(*x, floor) > 1.0);
            let breathing_due = self.breathing_due(cage);
            self.activity = match (species, self.activity) {
                ("pond_turtle", Activity::Sleep) if !daylight && submerged => Activity::Breathe,
                ("pond_turtle" | "bearded_dragon", Activity::Sleep | Activity::Breathe)
                    if !daylight && rng.random_bool(0.4) => Activity::Stir,
                ("pond_turtle" | "bearded_dragon", _) if !daylight => Activity::Sleep,
                ("pond_turtle", Activity::Rest) if breathing_due => Activity::Breathe,
                ("pond_turtle", Activity::Breathe) => {
                    self.breaths += 1;
                    Activity::Rest
                }
                ("pond_turtle", Activity::Rest) => {
                    self.breaths = 0;
                    Activity::Bask
                }
                ("pond_turtle", _) => Activity::Rest,
                ("leopard_gecko", Activity::Hide) => Activity::Cool,
                ("leopard_gecko", _) => Activity::Hide,
                (_, _) if cage.lamps.is_empty() => Activity::Rest,
                (_, Activity::Bask) => Activity::Cool,
                _ => Activity::Bask,
            };
            let landing = if species == "pond_turtle" && self.activity == Activity::Bask {
                let chosen = self.choose_landing(cage, *x, rng);
                if chosen.is_none() && !cage.turtle_landings.is_empty() {
                    self.activity = Activity::Rest;
                }
                chosen
            } else {
                None
            };
            let landing = if self.activity == Activity::Hide {
                let door = self.choose_shelter(cage, *x, rng);
                if door.is_none() {
                    self.activity = Activity::Cool;
                }
                door
            } else {
                self.shelter_rise = 12.0;
                landing
            };
            // A turtle needs a connected breathing spot before it can sleep
            // underwater. Prefer reachable dry ground if the pool is too small.
            let landing = if self.activity == Activity::Breathe
                || (self.activity == Activity::Sleep && submerged)
            {
                let air = Self::route(Activity::Breathe, species, cage, *x, None);
                let can_breathe = nose_fits_in_pool(cage, air) && cage.occupancy.skyline_y(air)
                    .is_some_and(|floor| (cage.depth_at(air, floor) - BREATH_DEPTH).abs() <= 7.0);
                if !can_breathe {
                    self.activity = if daylight { Activity::Rest } else { Activity::Sleep };
                    self.breaths = 2;
                    None
                } else if self.activity == Activity::Sleep {
                    Some(self.destination(species, cage, *x, Some(air)))
                } else {
                    Some(air)
                }
            } else {
                landing
            };
            if !cage.trails.perches.is_empty()
                && self.try_climb(species, cage, *x, daylight, rng)
            {
                self.advance_climb(species, cage, x, y, facing, dt, daylight);
                return;
            }
            let mut goal = landing.unwrap_or_else(|| self.destination(species, cage, *x, None));
            if species == "bearded_dragon" && self.activity == Activity::Bask {
                goal = self.choose_lamp(cage, *x, goal, rng);
            }
            if species == "leopard_gecko" && self.activity == Activity::Cool && daylight {
                goal = *x + (goal - *x).clamp(-110.0, 110.0);
            }
            if self.activity == Activity::Stir {
                goal = *x + (goal - *x).clamp(-18.0, 18.0);
            }
            self.target = Some(goal);
            self.remaining = match (species, self.activity) {
                (_, Activity::Breathe) => rng.random_range(1.3..2.4),
                (_, Activity::Stir) => rng.random_range(1.0..2.0),
                ("pond_turtle", Activity::Sleep) if submerged => rng.random_range(18.0..32.0),
                (_, Activity::Sleep) => rng.random_range(32.0..70.0),
                ("bearded_dragon", Activity::Bask) => rng.random_range(17.0..28.0),
                ("pond_turtle", Activity::Bask) => rng.random_range(4.0..8.0),
                (_, Activity::Hide) if daylight => rng.random_range(20.0..32.0),
                (_, Activity::Hide) => rng.random_range(5.0..10.0),
                ("leopard_gecko", Activity::Cool) if daylight => rng.random_range(3.0..6.0),
                ("leopard_gecko", Activity::Cool) => rng.random_range(6.0..12.0),
                _ => rng.random_range(5.0..11.0),
            } * self.dwell_factor(species, cage);
        }
        let distance = self.target.unwrap_or(*x) - *x;
        self.walking = distance.abs() > 1.0;
        if self.walking {
            *facing = if distance > 0.0 {
                Dir::Right
            } else {
                Dir::Left
            };
            let pace = match self.activity {
                Activity::Breathe | Activity::Sleep | Activity::Stir => 1.0,
                _ => self.effects.pace(),
            };
            // Only advance the gait faster during ordinary travel.
            self.elapsed += dt * (pace - 1.0);
            let speed = pace * if species == "pond_turtle" { 31.0 } else { 44.0 };
            let travel_dt = if self.distance_driven && self.activity != Activity::Stir {
                self.gait.approach(*facing, dt, species, distance.abs(), speed)
            } else {
                self.gait.step(*facing, dt, false)
            };
            let step = distance.abs().min(speed * travel_dt);
            *x += distance.signum() * step;
            let slope = self.walking_angle(cage, *x).rad();
            self.gait.travel(step / slope.cos(), body_size(species) as f64);
        } else {
            if self.distance_driven && matches!(self.activity, Activity::Rest | Activity::Bask | Activity::Cool)
                && self.shelter_depth <= 0. && cage.depth_at(*x, *y) <= 1.
            {
                self.gait.settle(dt);
            } else {
                self.gait.reset();
            }
            *x += distance;
            let seeks_shelter = self.activity == Activity::Hide
                || (species == "bearded_dragon" && self.activity == Activity::Cool);
            if seeks_shelter && cage.placed.iter().filter_map(|p| p.shelter_door())
                .any(|(door_x, door_y)| (*x - door_x).abs() <= 1.0 && (*y - door_y).abs() < 12.0)
            {
                self.shelter_depth = (self.shelter_depth + dt / 0.8).min(1.0);
            }
            self.remaining -= dt;
            if self.remaining <= 0.0 {
                self.target = None;
            }
        }
        if species == "bearded_dragon" {
            let near_heat = daylight && if cage.trails.perches.is_empty() {
                cage.lamps.iter().any(|lamp| (*x - lamp.origin.0).abs() < 92.0)
            } else {
                let ground = cage.occupancy.skyline_y(*x).unwrap_or(*y);
                cage.trails.sun(cage, super::trails::Point(*x, ground))
            };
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

    fn breathing_due(&self, cage: &CageLayout) -> bool {
        !cage.water_bounds.is_empty()
            && cage.waterline < (cage.inner.y + cage.inner.h) as f64
            && self.breaths < 2
    }

    fn dwell_factor(&self, species: &str, cage: &CageLayout) -> f64 {
        match (species, self.activity) {
            ("bearded_dragon", Activity::Cool | Activity::Rest)
            | ("leopard_gecko", Activity::Hide) => self.effects.rest(),
            ("pond_turtle", Activity::Rest) if !self.breathing_due(cage) => self.effects.rest(),
            ("bearded_dragon" | "pond_turtle", Activity::Bask)
            | ("leopard_gecko", Activity::Cool) => self.effects.exposed(),
            _ => 1.0,
        }
    }

    fn choose_lamp(&mut self, cage: &CageLayout, x: f64, usual: f64, rng: &mut impl Rng) -> f64 {
        let curiosity = self.effects.curiosity;
        let mut goal = usual;
        if curiosity != 0.0 && cage.lamps.len() > 1 && rng.random_bool(curiosity.abs()) {
            let previous = self.last_lamp.unwrap_or(usual);
            for lamp in &cage.lamps {
                let at = lamp.origin.0;
                let same = (at - previous).abs() < 92.0;
                if same != (curiosity < 0.0) {
                    continue;
                }
                // Use the same connected route as the default basking trip.
                let reachable = self.destination("bearded_dragon", cage, x, Some(at));
                if (at - reachable).abs() < 92.0 {
                    goal = reachable;
                    break;
                }
            }
        }
        self.last_lamp = Some(goal);
        goal
    }

    fn choose_shelter(&mut self, cage: &CageLayout, x: f64, rng: &mut impl Rng) -> Option<f64> {
        let mut doors = Vec::new();
        for part in &cage.placed {
            let Some((entry, sill)) = part.shelter_door() else { continue };
            let goal = self.destination("leopard_gecko", cage, x, Some(entry));
            if (entry - goal).abs() <= 1.0 && cage.occupancy.skyline_y(goal)
                .is_some_and(|ground| (ground - sill).abs() < 12.0) {
                doors.push((part.index, goal, (part.pose.sh * 0.17).clamp(12.0, 32.0)));
            }
        }
        if doors.iter().all(|(id, _, _)| self.visited_shelters.contains(id)) {
            let last = self.visited_shelters.pop();
            self.visited_shelters.clear();
            if doors.len() > 1 {
                self.visited_shelters.extend(last);
            }
        }
        doors.retain(|(id, _, _)| !self.visited_shelters.contains(id));
        let curiosity = self.effects.curiosity;
        let &(id, goal, rise) = if curiosity == 0.0 || doors.len() < 2 {
            doors.choose(rng)?
        } else {
            // Rank only unvisited reachable doors. Ties share the mean rank.
            let distance = |door: &(usize, f64, f64)| (door.1 - x).abs();
            doors.sort_by(|a, b| distance(a).total_cmp(&distance(b)));
            doors.choose_weighted(rng, |door| {
                let d = distance(door);
                let first = doors.partition_point(|other| distance(other) < d);
                let end = doors.partition_point(|other| distance(other) <= d);
                let rank = (first + end - 1) as f64 / (doors.len() - 1) as f64 - 1.0;
                1.0 + 2.0 * curiosity * rank
            }).ok()?
        };
        self.visited_shelters.push(id);
        self.shelter_rise = rise;
        Some(goal)
    }

    fn reachable_landings(&self, cage: &CageLayout, x: f64) -> Vec<(f64, f64)> {
        // Score each authored spot using the same connected walk as normal travel.
        let mut reachable = Vec::new();
        for &spot in &cage.turtle_landings {
            let foot = self.destination("pond_turtle", cage, x, Some(spot));
            if (spot - foot).abs() <= 1.0
                && cage
                    .occupancy
                    .skyline_y(foot)
                    .is_some_and(|y| cage.depth_at(foot, y) == 0.0)
            {
                reachable.push((spot, foot));
            }
        }
        reachable
    }

    fn choose_landing(&mut self, cage: &CageLayout, x: f64, rng: &mut impl Rng) -> Option<f64> {
        let reachable = self.reachable_landings(cage, x);
        // Retain the integer sampler at the reference setting for seeded replay.
        let &(spot, foot) = if self.effects.curiosity == 0.0 {
            reachable.choose_weighted(rng, |&(spot, _)| {
                if self.last_landing == Some(spot) { 1 } else { 4 }
            }).ok()?
        } else {
            reachable.choose_weighted(rng, |&(spot, _)| {
                if self.last_landing == Some(spot) { 1.0 } else { 4.0 + 10.0 * self.effects.curiosity }
            }).ok()?
        };
        self.last_landing = Some(spot);
        Some(foot)
    }

    fn destination(&self, species: &str, cage: &CageLayout, x: f64, landing: Option<f64>) -> f64 {
        Self::route(self.activity, species, cage, x, landing)
    }

    fn route(activity: Activity, species: &str, cage: &CageLayout, x: f64, landing: Option<f64>) -> f64 {
        let heat = cage.lamps.first().map_or(cage.inner.x as f64, |lamp| lamp.origin.0);
        let nearest_heat = |at: f64| cage.lamps.iter()
            .map(|lamp| (at - lamp.origin.0).abs())
            .fold(f64::INFINITY, f64::min);
        let hide = cage
            .placed
            .iter()
            .find_map(|p| p.shelter_door().map(|(x, _)| x));
        let pool_center = (cage.water_bounds.start + cage.water_bounds.end) * 0.5;
        let shelf = cage.placed.iter().find(|p| p.part_id == "basking_slate");
        // Leave the warmer end of the same broad stone accessible to the dragon.
        let bask = if species == "pond_turtle" && cage.bank.is_some() {
            shelf.map_or(heat, |p| p.pose.left + p.pose.sw * 0.30)
        } else {
            heat
        };
        let cool = hide.or_else(|| {
            cage.bank
                .as_ref()
                .map(|_| (cage.inner.x + cage.inner.w) as f64)
        });
        let score = |at: f64, floor: f64| {
            let depth = cage.depth_at(at, floor);
            if activity == Activity::Bask && species == "bearded_dragon" && landing.is_none()
                && !cage.trails.perches.is_empty() && !cage.trails.sun(cage, super::trails::Point(at, floor))
            {
                return f64::INFINITY;
            }
            match activity {
                Activity::Sleep => match landing {
                    Some(air) => (at - air).abs() + (BREATH_DEPTH + 8.0 - depth).max(0.0) * 3.0,
                    None if depth > 1.0 => f64::INFINITY,
                    None => (at - x).abs(),
                },
                Activity::Stir => -(at - x).abs(),
                Activity::Bask if landing.is_none() && cage.lamps.len() > 1 => {
                    nearest_heat(at) + depth * 6.0 + (at - x).abs() * 0.01
                }
                Activity::Bask => (at - landing.unwrap_or(bask)).abs() + depth * 6.0,
                // Start the walk from the actual exit, even with several shelters.
                Activity::Cool if species == "leopard_gecko" => -(at - x).abs(),
                Activity::Cool if cage.lamps.len() > 1 => -nearest_heat(at),
                Activity::Cool => {
                    cool.map_or_else(|| -(at - heat).abs(), |shade| (at - shade).abs())
                }
                Activity::Hide => (at - landing.or(hide).unwrap_or(cage.inner.x as f64)).abs(),
                Activity::Breathe => {
                    if !nose_fits_in_pool(cage, at) || depth <= 0.0 {
                        return f64::INFINITY;
                    }
                    (depth - BREATH_DEPTH).abs() * 8.0 + (at - x).abs() * 0.05
                }
                Activity::Rest if species == "pond_turtle" && cage.bank.is_some() => {
                    if let Some(center) = cage.pool_rest_x {
                        (at - center).abs() + (BREATH_DEPTH - depth).max(0.0)
                    } else {
                        -depth + (at - pool_center).abs() * 0.08
                    }
                }
                Activity::Rest => -(floor - cage.waterline) + (at - x).abs() * 0.012,
            }
        };
        let (margin, _) = clearance(species, cage.inner.w);
        let start = x.clamp(
            cage.inner.x as f64 + margin,
            (cage.inner.x + cage.inner.w) as f64 - margin,
        );
        let Some(y) = cage.occupancy.skyline_y(start) else {
            return start;
        };
        let mut best = (start, score(start, y));
        for dir in [-1.0, 1.0] {
            for (at, floor) in ground_steps(cage, species, start, dir) {
                let cost = score(at, floor);
                if cost < best.1 {
                    best = (at, cost);
                }
            }
        }
        best.0
    }
}

/// Share step, water and body limits between regular walks and branch approaches.
fn ground_steps<'a>(
    cage: &'a CageLayout,
    species: &str,
    mut x: f64,
    direction: f64,
) -> impl Iterator<Item = (f64, f64)> + 'a {
    let (margin, height) = clearance(species, cage.inner.w);
    let lo = cage.inner.x as f64 + margin;
    let hi = (cage.inner.x + cage.inner.w) as f64 - margin;
    let aquatic = species == "pond_turtle";
    let mut last = cage.occupancy.skyline_y(x);
    std::iter::from_fn(move || {
        x += direction;
        if x < lo || x > hi { return None; }
        let y = cage.occupancy.skyline_y(x)?;
        if y < cage.inner.y as f64 + height || (y - last?).abs() > 12.
            || (!aquatic && cage.depth_at(x, y) > 1.) {
            return None;
        }
        last = Some(y);
        Some((x, y))
    })
}

/// Validate a shared habitat with the same connected-route search used by residents.
pub fn editor_foothold(
    cage: &CageLayout,
    species: &str,
    x: f64,
    habitat: Habitat,
) -> Option<(f64, f64)> {
    let foot = foothold(cage, species, x)?;
    if habitat != Habitat::Pond {
        return Some(foot);
    }
    let mut resident = Resident::default();
    if species == "pond_turtle" {
        resident.activity = Activity::Rest;
        let rest = resident.destination(species, cage, foot.0, None);
        let depth = |x| {
            cage.occupancy
                .skyline_y(x)
                .map_or(0., |y| cage.depth_at(x, y))
        };
        if depth(rest) < BREATH_DEPTH - 7. {
            return None;
        }
        resident.activity = Activity::Breathe;
        let nose = resident.destination(species, cage, rest, None);
        if !nose_fits_in_pool(cage, nose) || (depth(nose) - BREATH_DEPTH).abs() > 7. {
            return None;
        }
        resident.activity = Activity::Bask;
        let can_land = if cage.turtle_landings.is_empty() {
            depth(resident.destination(species, cage, rest, None)) <= 1.
        } else {
            !resident.reachable_landings(cage, rest).is_empty()
        };
        if !can_land {
            return None;
        }
    } else {
        if cage
            .bank
            .as_deref()
            .is_some_and(|(_, pose)| cage.waterline <= pose.top)
        {
            return None;
        }
        resident.activity = Activity::Bask;
        let left = resident.destination(species, cage, foot.0, Some(cage.inner.x as f64));
        let right = resident.destination(
            species,
            cage,
            foot.0,
            Some((cage.inner.x + cage.inner.w) as f64),
        );
        if right - left < clearance(species, cage.inner.w).0 {
            return None;
        }
    }
    Some(foot)
}

#[cfg(test)]
mod tests {
    #[test]
    fn gestures_never_compete_with_water_sleep_or_shelter_entries() {
        use crate::vivarium::{LayoutLoader, inner_rect};
        let cage = LayoutLoader::preset(Habitat::Dry).cage(inner_rect(logical_width(120), 464));
        let (x,y) = foothold(&cage, "pond_turtle", 500.).unwrap();
        let mut r = Resident { target: Some(x), remaining: 5., ..Default::default() };
        assert!(r.gesture_ready("pond_turtle",&cage,x,y,true));
        assert!(!r.gesture_ready("pond_turtle",&cage,x,y,false));
        assert!(!r.gesture_ready("pond_turtle",&cage,10.,y,true));
        for activity in [Activity::Sleep, Activity::Breathe, Activity::Stir, Activity::Hide] {
            r.activity=activity;
            assert!(!r.gesture_ready("pond_turtle",&cage,x,y,true));
        }
        r.activity=Activity::Cool;
        r.shelter_depth=0.1;
        assert!(!r.gesture_ready("leopard_gecko",&cage,x,y,false));
        r.shelter_depth=0.;
        r.walking=true;
        assert!(!r.gesture_ready("leopard_gecko",&cage,x,y,false));
    }

    #[test]
    fn arrival_on_dry_ground_briefly_keeps_the_chest_up() {
        use rand::{SeedableRng, rngs::SmallRng};
        use crate::vivarium::{layout::LayoutLoader, inner_rect};
        let cage = LayoutLoader::preset(Habitat::Dry).cage(inner_rect(logical_width(120), 464));
        for species in ["pond_turtle", "bearded_dragon"] {
            for fps in [10, 15, 30, 60] {
                let (mut x, mut y) = foothold(&cage, species, 500.).unwrap();
                let goal = x + 16.;
                let mut r = Resident { target: Some(goal), remaining: 4., distance_driven: true, ..Default::default() };
                let mut dir = Dir::Right;
                let mut rng = SmallRng::seed_from_u64(7);
                let mut poses = Vec::new();
                for _ in 0..fps * 2 {
                    r.tick(species, &cage, &mut x, &mut y, &mut dir, 1. / f64::from(fps), true, &mut rng);
                    if !r.walking {
                        assert_eq!(x, goal);
                        let pose = r.sprite(dir, None);
                        assert!(pose.mirror);
                        if poses.last() != Some(&pose.name) {
                            poses.push(pose.name);
                        }
                    }
                }
                assert_eq!(poses, ["s-stand-up", "s-stand-close", "s-lie"]);
            }
        }
    }

    #[test]
    fn burst_walk_visits_the_same_target_without_overshooting() {
        use rand::{SeedableRng, rngs::SmallRng};
        use crate::vivarium::{layout::LayoutLoader, inner_rect};
        let cage = LayoutLoader::preset(Habitat::Dry).cage(inner_rect(logical_width(120), 464));
        for fps in [10, 15, 30, 60] {
            let (mut x, mut y) = foothold(&cage, "bearded_dragon", 500.).unwrap();
            let goal = x + 200.;
            let mut r = Resident { target: Some(goal), remaining: 2., distance_driven: true, ..Default::default() };
            let mut dir = Dir::Left;
            let mut rng = SmallRng::seed_from_u64(7);
            let mut paused = false;
            for _ in 0..fps*5 {
                let last = x;
                r.tick("bearded_dragon", &cage, &mut x, &mut y, &mut dir, 1./f64::from(fps), true, &mut rng);
                assert!((last..=goal).contains(&x));
                paused |= last == x && r.walking;
            }
            assert!(paused);
            assert_eq!(x, goal);
        }
    }

    #[test]
    fn walk_matches_free_roam_in_both_directions() {
        use crate::{behavior::State, manifest::Manifest, sprite_map::sprite_for_state};
        for (toml, frames) in [
            (include_str!("../../assets/pond_turtle/manifest.toml"), 8),
            (include_str!("../../assets/bearded_dragon/manifest.toml"), 12),
            (include_str!("../../assets/leopard_gecko/manifest.toml"), 10),
        ] {
            let mut manifest: Manifest = toml::from_str(toml).unwrap();
            let anims = manifest.playable_animations();
            let anim = &anims["walk"];
            assert_eq!(anim.frames, frames);
            for dir in [Dir::Left, Dir::Right] {
                let mut resident = Resident { walking: true, ..Default::default() };
                for tick in 0..frames * 3 {
                    let pose = resident.sprite(dir, Some(anim));
                    assert_eq!(pose.name, format!("s-walk-{}", tick % frames));
                    let walking = State::Walking { dir, frame: tick, frame_elapsed: 0. };
                    assert_eq!(pose, sprite_for_state(&walking, dir, &anims));
                    resident.gait.travel(anim.stride_px / f64::from(frames), 512.);
                }
            }
            manifest.sprites.remove("s-walk-1");
            assert_eq!(manifest.playable_animations()["walk"].frames, 1);
            manifest.sprites.remove("s-walk-0");
            assert_eq!(crate::sprite_map::walk_sprite(3, Dir::Left, manifest.playable_animations().get("walk")).name, "s-stand");
        }
    }

    use super::*;
    use crate::vivarium::{LayoutLoader, inner_rect};
    use rand::SeedableRng;
    use std::rc::Rc;

    #[test]
    fn sand_covers_every_width_and_layout_is_shared_between_ticks() {
        let mut loader = LayoutLoader::preset(Habitat::Dry);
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
    fn gecko_visits_all_three_openings_and_leaves_each_at_its_sill() {
        let mut loader = LayoutLoader::preset(Habitat::Shelters);
        for cm in [90, 120] {
            let cage = loader.cage(inner_rect(logical_width(cm), 352));
            let openings: Vec<_> = cage.placed.iter().filter_map(|p| p.shelter_door()).collect();
            assert_eq!(openings.len(), 3);
            let mut rng = rand::rngs::SmallRng::seed_from_u64(31);
            let mut resident = Resident::default();
            let (mut x, mut y) = (logical_width(cm) as f64 * 0.55, 0.0);
            let mut facing = Dir::Right;
            let mut visits = Vec::new();
            let mut inside = None;
            for _ in 0..12000 {
                resident.tick("leopard_gecko", &cage, &mut x, &mut y, &mut facing, 0.05, false, &mut rng);
                if resident.shelter_depth > 0.0 {
                    let id = openings.iter().position(|&(door, _)| (door - x).abs() < 1.0).unwrap();
                    assert_eq!(*inside.get_or_insert(id), id);
                } else if let Some(id) = inside.take() {
                    assert!((x - openings[id].0).abs() < 1.0);
                    visits.push(id);
                    if visits.len() == 3 { break; }
                }
            }
            visits.sort_unstable();
            assert_eq!(visits, vec![0, 1, 2]);
        }
    }

    #[test]
    fn gecko_enters_and_exits_only_at_the_doorway() {
        let mut loader = LayoutLoader::preset(Habitat::Dry);
        let cage = loader.cage(inner_rect(logical_width(90), 300));
        let (door, _) = cage.placed.iter().find_map(|p| p.shelter_door()).unwrap();
        for daylight in [true, false] {
            for start in [door - 86.0, door + 180.0] {
                let mut rng = rand::rngs::SmallRng::seed_from_u64(7);
                let mut resident = Resident::default();
                let (mut x, mut y) = (start, cage.occupancy.skyline_y(start).unwrap());
                let mut facing = Dir::Right;
                let mut rested = false;
                let mut departed = false;
                for _ in 0..1000 {
                    resident.tick("leopard_gecko", &cage, &mut x, &mut y, &mut facing, 0.05, daylight, &mut rng);
                    if resident.shelter_depth > 0.0 {
                        assert!((door - x).abs() <= 1.0 && !resident.walking);
                    }
                    assert_eq!(resident.sprite(facing, None).name == "s-lie-sleep",
                        resident.shelter_depth == 1.0 && resident.target.is_some());
                    if rested && resident.shelter_depth < 1.0 {
                        assert_ne!(resident.sprite(facing, None).name, "s-lie-sleep");
                    }
                    rested |= resident.shelter_depth == 1.0;
                    if rested && (door - x).abs() > 20.0 {
                        assert!(!resident.behind_shelter());
                        departed = true;
                        break;
                    }
                }
                assert!(rested && departed, "incomplete doorway visit from {start}");
            }
        }
    }

    #[test]
    fn night_rest_preserves_air_and_dry_ground_until_morning() {
        for habitat in [Habitat::Pond, Habitat::Dry] {
            let mut loader = LayoutLoader::preset(habitat);
            let cage = loader.cage(inner_rect(logical_width(120), 416));
            for (species, start) in [("pond_turtle", 390.), ("bearded_dragon", 850.)] {
                for (seed, dt) in [(7, 0.05), (18, 1. / 12.), (43, 0.1)] {
                    let mut rng = rand::rngs::SmallRng::seed_from_u64(seed);
                    let mut resident = Resident::default();
                    let (mut x, mut y) = foothold(&cage, species, start).unwrap();
                    let mut facing = Dir::Left;
                    let (mut sleep, mut breath, mut stir) = (0., false, false);
                    for _ in 0..(900. / dt) as usize {
                        let old = x;
                        resident.tick(species, &cage, &mut x, &mut y, &mut facing, dt, false, &mut rng);
                        assert!((old - x).abs() <= 44. * dt + 0.01);
                        assert_ne!(resident.activity, Activity::Bask);
                        if species == "bearded_dragon" {
                            assert!(cage.depth_at(x, y) <= 1.);
                        }
                        if !resident.walking {
                            if resident.activity == Activity::Sleep {
                                assert_eq!(resident.sprite(facing, None).name, "s-lie-sleep");
                                sleep += dt;
                            }
                            if resident.activity == Activity::Breathe {
                                assert!(nose_fits_in_pool(&cage, x));
                                breath = true;
                            }
                            stir |= resident.activity == Activity::Stir;
                        }
                    }
                    assert!(sleep > 720. && stir, "{species} {habitat:?} {seed}: {sleep}");
                    assert_eq!(breath, species == "pond_turtle" && habitat == Habitat::Pond);
                    for _ in 0..(10. / dt) as usize {
                        resident.tick(species, &cage, &mut x, &mut y, &mut facing, dt, true, &mut rng);
                    }
                    assert!(!matches!(resident.activity, Activity::Sleep | Activity::Stir));
                }
            }
        }
    }

    #[test]
    fn gecko_explores_longer_at_night_and_never_sleeps_outside() {
        let mut loader = LayoutLoader::preset(Habitat::Dry);
        let mut cage = loader.cage(inner_rect(logical_width(120), 416));
        for seed in [1, 7, 101] {
            let outside = |daylight| {
                let mut rng = rand::rngs::SmallRng::seed_from_u64(seed);
                let mut resident = Resident::default();
                let (mut x, mut y) = foothold(&cage, "leopard_gecko", 240.).unwrap();
                let mut facing = Dir::Left;
                let mut ticks = 0;
                for _ in 0..6000 {
                    resident.tick("leopard_gecko", &cage, &mut x, &mut y, &mut facing, 0.1, daylight, &mut rng);
                    if resident.shelter_depth == 0. { ticks += 1; }
                }
                ticks
            };
            assert!(outside(false) > outside(true) * 2);
        }
        for missing in [false, true] {
            let cage = Rc::make_mut(&mut cage);
            if missing {
                cage.placed.clear();
            } else {
                for part in &mut cage.placed { part.pose.top -= 200.; }
            }
            let mut rng = rand::rngs::SmallRng::seed_from_u64(13);
            let mut resident = Resident::default();
            let (mut x, mut y) = foothold(cage, "leopard_gecko", 240.).unwrap();
            let mut facing = Dir::Left;
            for _ in 0..1200 {
                resident.tick("leopard_gecko", cage, &mut x, &mut y, &mut facing, 0.05, true, &mut rng);
                assert_eq!(resident.shelter_depth, 0.);
                assert!(resident.visited_shelters.is_empty());
            }
        }
    }

    #[test]
    fn dragon_reaches_the_lit_perch_and_returns_to_shade() {
        let mut loader = LayoutLoader::preset(Habitat::Dry);
        let cage = loader.cage(inner_rect(logical_width(120), 640));
        let (mut x, mut y) = (685.0, 0.0);
        let mut facing = Dir::Left;
        let mut resident = Resident::default();
        let mut rng = rand::rngs::SmallRng::seed_from_u64(42);
        let heat = cage.lamps[0].origin.0;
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
                && resident.sprite(facing, None).name == "s-stand"
            {
                basked = true;
            }
            if basked
                && !resident.walking
                && x < heat - 240.0
                && resident.sprite(facing, None).name == "s-stand"
            {
                return;
            }
        }
        panic!("dragon did not complete a bask and retreat at x={x}, y={y}");
    }

    #[test]
    fn turtle_breathes_from_a_submerged_foothold_and_hauls_out() {
        let mut loader = LayoutLoader::preset(Habitat::Pond);
        for cm in [45, 60, 90, 120] {
            let cage = loader.cage(inner_rect(logical_width(cm), 464));
            verify_turtle_cycle(&cage, cm);
        }
    }

    #[test]
    fn shared_shore_has_a_dry_dragon_route_and_a_return_trip_for_the_turtle() {
        use crate::vivarium::{edit, editor, VivariumConfig};
        for (cm, combined, two_lamps) in [
            (45, false, false), (60, false, false), (90, false, false),
            (120, false, false), (120, true, false), (120, true, true),
        ] {
            let mut loader = LayoutLoader::preset(Habitat::Pond);
            let inner = inner_rect(logical_width(cm), 464);
            let cage = if combined {
                let cfg = VivariumConfig {
                    logical_w: logical_width(cm),
                    logical_h: 464,
                    habitat: Habitat::Pond,
                    ..Default::default()
                };
                let mut session = editor::Session::new(&mut loader, &cfg, true);
                session.change(editor::SAND_RAMP, 1., &loader.parts).unwrap();
                if two_lamps {
                    let i = edit::add(&mut session.draft, "basking_lamp", &loader.parts).unwrap();
                    session.draft.instances[i].center_fraction = Some(0.14);
                    session.draft.instances[i].watts = 35;
                    session.draft.instances[i].y = edit::PX_PER_CM * 4.;
                }
                let cage = super::super::layout::resolve_layout(inner, &session.draft, &loader.parts);
                assert_eq!(cage.turtle_landings.len(), 2);
                let rest = cage.pool_rest_x.unwrap();
                let bottom = cage.occupancy.skyline_y(rest).unwrap();
                assert!((cage.depth_at(rest, bottom) / edit::PX_PER_CM - 7.).abs() < 0.3);
                Rc::new(cage)
            } else {
                loader.cage(inner)
            };
            let mut dragon = Resident::default();
            let mut turtle = Resident::default();
            let (mut dx, mut dy) =
                foothold(&cage, "bearded_dragon", 0.82 * cage.inner.w as f64).unwrap();
            let (mut tx, mut ty) =
                foothold(&cage, "pond_turtle", 0.30 * cage.inner.w as f64).unwrap();
            let (mut df, mut tf) = (Dir::Left, Dir::Left);
            let mut rng = rand::rngs::SmallRng::seed_from_u64(101);
            let (mut warmed, mut cooled, mut hauled, mut returned) = (false, false, false, false);
            let platform = cage.placed.iter().find(|p| p.part_id == "shore_ramp");
            assert_eq!(platform.is_some(), cm == 120 && !combined);
            let mut visited = vec![false; cage.turtle_landings.len()];
            for _ in 0..16000 {
                dragon.tick(
                    "bearded_dragon",
                    &cage,
                    &mut dx,
                    &mut dy,
                    &mut df,
                    0.05,
                    true,
                    &mut rng,
                );
                turtle.tick(
                    "pond_turtle",
                    &cage,
                    &mut tx,
                    &mut ty,
                    &mut tf,
                    0.05,
                    true,
                    &mut rng,
                );
                assert_eq!(cage.depth_at(dx, dy), 0.0, "wet dragon in {cm} cm");
                let heat = cage.lamps[0].origin.0;
                warmed |=
                    !dragon.walking && dragon.activity == Activity::Bask && (dx - heat).abs() < 8.0;
                let dry_trip = if cm >= 90 { 100.0 } else { 12.0 };
                cooled |= warmed
                    && !dragon.walking
                    && dragon.activity == Activity::Cool
                    && dx > heat + dry_trip;
                if !turtle.walking && turtle.activity == Activity::Bask {
                    assert_eq!(cage.depth_at(tx, ty), 0.0);
                    if !visited.is_empty() {
                        let index = cage
                            .turtle_landings
                            .iter()
                            .position(|spot| (spot - tx).abs() <= 1.0)
                            .expect("turtle must reach an authored dry landing");
                        visited[index] = true;
                    }
                    hauled = true;
                }
                returned |= hauled
                    && !turtle.walking
                    && turtle.activity == Activity::Rest
                    && cage.depth_at(tx, ty) > 60.0;
                if !turtle.walking && turtle.activity == Activity::Rest {
                    if let Some(platform) = platform {
                        let half_body = 616.0 * TURTLE_SIZE as f64 / 1024.0;
                        assert!(tx - half_body > platform.pose.left + platform.pose.sw);
                        assert!(tx + half_body < cage.inner.x as f64 + 0.38 * cage.inner.w as f64);
                    }
                    if cooled && returned && visited.iter().all(|&v| v) {
                        break;
                    }
                }
            }
            assert!(
                cooled && returned && visited.iter().all(|&v| v),
                "incomplete return trip in {cm} cm, combined={combined}, warmed={warmed}, cooled={cooled}, returned={returned}, visited={visited:?}"
            );
        }
    }

    #[test]
    fn a_submerged_or_unreachable_landing_is_skipped() {
        let mut loader = LayoutLoader::preset(Habitat::Pond);
        let mut cage = (*loader.cage(inner_rect(logical_width(120), 464))).clone();
        let left = cage.turtle_landings[0];
        let bottom = cage.pool_rest_x.unwrap();
        cage.turtle_landings = vec![bottom, left, -100.0];
        let mut resident = Resident {
            activity: Activity::Bask,
            ..Resident::default()
        };
        let mut rng = rand::rngs::SmallRng::seed_from_u64(64);
        assert!((resident.choose_landing(&cage, bottom, &mut rng).unwrap() - left).abs() <= 1.0);
        cage.turtle_landings.remove(1);
        assert!(resident.choose_landing(&cage, bottom, &mut rng).is_none());
    }

    fn verify_turtle_cycle(cage: &CageLayout, cm: u32) {
        let (mut x, mut y) = foothold(cage, "pond_turtle", cage.inner.w as f64 * 0.35).unwrap();
        let mut facing = Dir::Left;
        let mut resident = Resident::default();
        let mut rng = rand::rngs::SmallRng::seed_from_u64(99);
        let mut breathed = false;
        let mut rested = false;
        let mut climbed = false;
        for _ in 0..4000 {
            resident.tick(
                "pond_turtle",
                cage,
                &mut x,
                &mut y,
                &mut facing,
                0.05,
                true,
                &mut rng,
            );
            let angle = resident.walking_angle(cage, x);
            climbed |= resident.activity == Activity::Bask
                && ((angle == super::super::AngleId::Rise20 && facing == Dir::Right)
                    || (angle == super::super::AngleId::Fall20 && facing == Dir::Left));
            if !resident.walking && resident.activity == Activity::Breathe {
                let direction = if facing == Dir::Right { 1.0 } else { -1.0 };
                let scale = TURTLE_SIZE as f64 / 512.0;
                let surface = cage.water_surface(x + direction * 253.0 * scale, 0.5);
                let foot = resident.drawing_foot(cage, x, y, facing, 0.5);
                assert!((y - foot).abs() < 7.0, "no nearby foothold in {cm} cm");
                let nostril = foot - (386.0 - 66.0) * scale;
                let eye_top = foot - (386.0 - 73.0) * scale;
                assert!(nostril < surface && surface < eye_top);
                breathed = true;
            }
            if !resident.walking && resident.activity == Activity::Rest {
                rested |= y - 239.0 * TURTLE_SIZE as f64 / 512.0 > cage.waterline;
            }
            if climbed && rested && breathed
                && !resident.walking
                && resident.activity == Activity::Bask
                && y + 2.0 < cage.waterline
            {
                return;
            }
        }
        panic!("turtle did not complete a breath and haul-out in {cm} cm at x={x}, y={y}");
    }
}

#[cfg(test)]
mod personality_tests;
