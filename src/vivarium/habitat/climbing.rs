//! Temporary visits to authored perches. Every trip includes a way back.
#[cfg(test)]
mod tests;
use super::{Activity, Resident, foothold, ground_steps};
use crate::behavior::Dir;
use crate::sprite_map::SpriteRef;
use crate::vivarium::{
    AngleId, CageLayout,
    trails::{self, Network, Paths, Perch, Point, Step},
};
use rand::Rng;
use std::{
    collections::VecDeque,
    ops::RangeInclusive,
    rc::{Rc, Weak},
};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Motion {
    Approach,
    Walk(AngleId),
    Grip,
    Pause { sunny: bool },
    LookDown,
    Jump,
    Slip,
    Shock,
    Overturn,
    Recover,
}

#[derive(Debug, Clone, Copy)]
struct Leg {
    end: Point,
    motion: Motion,
    seconds: f64,
}

impl Leg {
    fn hold(end: Point, motion: Motion, seconds: f64) -> Self {
        Self {
            end,
            motion,
            seconds,
        }
    }
    fn walk(start: Point, end: Point, wall: bool) -> Self {
        let dy = end.1 - start.1;
        let dx = end.0 - start.0;
        let angle = if dy.abs() < dx.abs() * 0.19 {
            AngleId::Flat
        } else if dx * dy < 0. {
            AngleId::Rise20
        } else {
            AngleId::Fall20
        };
        Self {
            end,
            motion: if wall {
                Motion::Grip
            } else {
                Motion::Walk(angle)
            },
            seconds: 0.,
        }
    }
    fn airborne(self) -> bool {
        matches!(self.motion, Motion::Jump | Motion::Slip)
    }
    fn position(self, start: Point, t: f64) -> Point {
        let mut p = start.between(self.end, t);
        if self.airborne() {
            // Constant horizontal speed and gravity. A slip has no takeoff impulse.
            let rise = if self.motion == Motion::Jump {
                110.
            } else {
                0.
            };
            p.1 = start.1 + (self.end.1 - start.1) * t * t - rise * self.seconds * t * (1. - t);
        }
        p
    }
}

#[derive(Clone, Copy)]
enum Contact {
    Turtle(crate::turtle_motion::Pose),
    Dragon(crate::dragon_motion::Pose),
}
impl Contact {
    fn grip_x(self, width: u32, mirror: bool) -> f64 {
        match self {
            Self::Turtle(p) => p.grip_x(width, mirror),
            Self::Dragon(p) => p.grip_x(width, mirror),
        }
    }
    fn sprite(self, mirror: bool) -> SpriteRef {
        match self {
            Self::Turtle(p) => p.sprite(mirror),
            Self::Dragon(p) => p.sprite(mirror),
        }
    }
}

pub(super) struct Trip {
    graph: Weak<Network>,
    grip_offset: f64,
    trunk_start: Option<Point>,
    contact: Option<(Contact, f64)>,
    legs: VecDeque<Leg>,
    origin: Point,
    time: f64,
}

impl Trip {
    fn new(graph: &Rc<Network>, species: &str, legs: VecDeque<Leg>, origin: Point) -> Self {
        Self {
            graph: Rc::downgrade(graph),
            trunk_start: None,
            contact: None,
            grip_offset: if species == "pond_turtle" { 80. } else { 165. },
            legs,
            origin,
            time: 0.,
        }
    }

    // A trunk is split at its midpoint for routing. Keep the same phase
    // across adjacent vertical edges and only mount at the outer endpoints.
    fn grip_span(&self) -> (Point, Point, bool) {
        let from = self.trunk_start.unwrap_or(self.origin);
        let up = self.legs[0].end.1 < self.origin.1;
        let mut target = self.origin;
        for leg in &self.legs {
            if leg.motion != Motion::Grip || (leg.end.1 < target.1) != up {
                break;
            }
            target = leg.end;
        }
        (from, target, up)
    }

    fn grip_seconds(&self, dragon: bool) -> f64 {
        let (from, target, up) = self.grip_span();
        let height = (from.1 - target.1).abs().max(0.01);
        let total = if dragon {
            let scale = super::body_size("bearded_dragon") as f64 / 512.;
            crate::dragon_motion::trunk_seconds(height / scale, up)
        } else {
            crate::turtle_motion::trunk_seconds(height * 512. / super::TURTLE_SIZE as f64, up)
        };
        total * (self.legs[0].end.1 - self.origin.1).abs() / height
    }

    fn update_contact(&mut self, y: f64, turtle: bool, dragon: bool, dt: f64) {
        self.contact = None;
        if !(turtle || dragon) || self.legs.front().is_none_or(|leg| leg.motion != Motion::Grip) {
            self.trunk_start = None;
            return;
        }
        let (from, target, up) = self.grip_span();
        self.trunk_start = Some(from);
        let height = (from.1 - target.1).abs().max(0.01);
        let t = (y - from.1).abs() / height;
        if dragon {
            let scale = super::body_size("bearded_dragon") as f64 / 512.;
            let pose = crate::dragon_motion::trunk(height / scale, t, up);
            self.contact = Some((Contact::Dragon(pose), from.1.min(target.1) + pose.bottom * scale));
            return;
        }
        let scale = super::TURTLE_SIZE as f64 / 512.;
        let pose = crate::turtle_motion::trunk(height / scale, t, up, dt);
        let bottom = from.1.min(target.1) + (pose.y + crate::turtle_motion::HALF_HEIGHT) * scale;
        self.contact = Some((Contact::Turtle(pose), bottom));
    }

    pub(super) fn grip_x(&self, width: u32, mirror: bool) -> Option<f64> {
        Some(self.contact?.0.grip_x(width, mirror))
    }

    pub(super) fn grip_foot(&self, cage: &CageLayout, x: f64, y: f64) -> Option<f64> {
        if let Some((_, bottom)) = self.contact {
            return Some(bottom);
        }
        if self.legs.front()?.motion != Motion::Grip {
            return None;
        }
        // Wall poses include a long hanging tail. Blend toward the bottom
        // anchor as the tail approaches the substrate.
        let floor = cage.occupancy.skyline_y(x)?;
        Some(y + ((floor - y) * 0.65).clamp(0., self.grip_offset))
    }

    pub(super) fn angle(&self) -> Option<AngleId> {
        match self.legs.front()?.motion {
            Motion::Approach => None,
            Motion::Walk(angle) => Some(angle),
            Motion::Overturn => Some(AngleId::Overturned),
            _ => Some(AngleId::Flat),
        }
    }

    pub(super) fn sprite(&self, facing: Dir, elapsed: f64, warming: f64) -> Option<SpriteRef> {
        if let Some((pose, _)) = self.contact {
            return Some(pose.sprite(facing == Dir::Right));
        }
        let name = match self.legs.front()?.motion {
            Motion::Approach | Motion::Walk(_) => return None,
            Motion::Grip => [
                "s-hang-wall-0",
                "s-hang-wall-1",
                "s-hang-wall-2",
                "s-hang-wall-1",
            ][(elapsed * 4.) as usize % 4],
            Motion::Pause { sunny: true } if warming > 0.68 => "s-stand",
            Motion::Pause { sunny: true } => "s-sit",
            Motion::Pause { .. } => "s-lie",
            Motion::LookDown => "s-peek-down",
            Motion::Jump => "s-jump",
            Motion::Slip | Motion::Shock => "f-shocked",
            Motion::Overturn => "f-lie",
            Motion::Recover => "f-sit",
        };
        Some(SpriteRef {
            name: name.into(),
            mirror: name.starts_with("s-") && facing == Dir::Right,
        })
    }
}

fn exit(steps: &[Step], legs: &mut VecDeque<Leg>) {
    for pair in steps.windows(2).rev() {
        legs.push_back(Leg::walk(pair[1].end, pair[0].end, pair[1].wall));
    }
}

// Only the dry ground component accessible from the entrance can receive a fall.
// If a reachable lower perch interrupts the descent, use its own return route.
fn descent(
    cage: &CageLayout,
    species: &str,
    perch: Perch,
    paths: &Paths,
    ground: &RangeInclusive<f64>,
) -> Option<VecDeque<Leg>> {
    let graph = &cage.trails;
    let center = graph.point(perch.center);
    let tip = graph.free_tip(perch, species)?;
    let turtle = species == "pond_turtle";
    let direction = (tip.0 - center.0).signum();
    let x = tip.0 + direction * if turtle { 12. } else { 48. };
    let floor = cage.occupancy.skyline_y(x)?;
    let mut land = Point(x, floor);
    let mut lower = None;
    if let Some((_, y)) = graph
        .intersections(x)
        .filter(|(_, y)| *y > tip.1 && *y < floor)
        .min_by(|a, b| a.1.total_cmp(&b.1))
    {
        let shelf = graph.perches.iter().find(|other| {
            let [a, b] = other.ends.map(|i| graph.point(i));
            let local = (x - a.0) / (b.0 - a.0);
            paths.reaches(other.center)
                && graph.can_rest(**other, species)
                && (0.2..=0.8).contains(&local)
                && (a.between(b, local).1 - y).abs() <= 2.
        })?;
        land.1 = y;
        lower = Some(shelf);
    } else if !ground.contains(&x) {
        return None;
    }
    let delta = land.1 - tip.1;
    if !(48.0..=if turtle { 175. } else { 225. }).contains(&delta) {
        return None;
    }
    let v: f64 = if turtle { 0. } else { 110. };
    let gravity = 950.;
    let seconds = (v + (v * v + 2. * gravity * delta).sqrt()) / gravity;
    let fall = Leg::hold(
        land,
        if turtle { Motion::Slip } else { Motion::Jump },
        seconds,
    );
    // Check the exact arc used for rendering, including lamp and wall clearance.
    for i in 0..=48 {
        let p = fall.position(tip, i as f64 / 48.);
        if !trails::fits(cage, species, p, if turtle { 92. } else { 156. })
            || graph
                .intersections(p.0)
                .any(|(_, y)| y > tip.1 + 3. && y < land.1 - 2. && y <= p.1 + 4.)
        {
            return None;
        }
    }
    let mut legs = VecDeque::from([
        Leg::walk(center, tip, false),
        Leg::hold(tip, Motion::LookDown, if turtle { 1.45 } else { 0.48 }),
        fall,
    ]);
    if turtle {
        legs.push_back(Leg::hold(land, Motion::Shock, 0.36));
        legs.push_back(Leg::hold(land, Motion::Overturn, 0.9));
        legs.push_back(Leg::hold(land, Motion::Recover, 0.7));
    } else {
        legs.push_back(Leg::hold(land, Motion::Recover, 0.45));
    }
    if let Some(shelf) = lower {
        let mid = graph.point(shelf.center);
        legs.push_back(Leg::walk(land, mid, false));
        exit(&paths.route(graph, shelf.center), &mut legs);
    }
    Some(legs)
}

impl Resident {
    #[cfg(windows)]
    pub(crate) fn on_climbing_face(&self) -> bool {
        self.climb.as_ref().is_some_and(|trip| trip.contact.is_some())
    }

    /// A freshly transferred resident can arrive directly on a connected perch.
    pub(super) fn resume_perch(
        &mut self,
        cage: &CageLayout,
        species: &str,
        x: f64,
        y: f64,
        daylight: bool,
    ) {
        let graph = &cage.trails;
        let Some(perch) = graph.nearby(species, x, y) else {
            return;
        };
        let center = graph.point(perch.center);
        if center.distance(Point(x, y)) > 0.01 || self.climb.is_some() {
            return;
        }
        let path = graph.all_paths(species).route(graph, perch.center);
        if path.len() < 2 {
            return;
        }
        let sunny = daylight && !perch.covered && graph.sun(cage, center);
        let mut legs = VecDeque::from([Leg::hold(center, Motion::Pause { sunny }, 5.)]);
        exit(&path, &mut legs);
        self.climb = Some(Trip::new(graph, species, legs, center));
        self.daylight = Some(daylight);
        self.last_perch = Some(perch.center);
    }

    pub(super) fn try_climb(
        &mut self,
        species: &str,
        cage: &CageLayout,
        x: f64,
        daylight: bool,
        rng: &mut impl Rng,
    ) -> bool {
        // Sleep, shelter entry and surfacing always run their normal cycles.
        let chance = match (species, self.activity, daylight) {
            ("bearded_dragon", Activity::Bask | Activity::Rest, true) => 0.78,
            ("pond_turtle", Activity::Bask, true) => 0.46,
            ("leopard_gecko", Activity::Cool, false) => 0.55,
            _ => return false,
        };
        if !rng.random_bool((chance + 1.35 * (1. - self.effects.rest())).clamp(0., 1.)) {
            return false;
        }
        let graph = &cage.trails;
        let ground = ground_range(cage, species, x);
        let paths = graph.paths(species, ground.clone(), rng.random_bool(0.5));
        let mut best = None;
        let mut best_score = f64::NEG_INFINITY;
        for &p in &graph.perches {
            if !paths.reaches(p.center) || !graph.can_rest(p, species) {
                continue;
            }
            let center = graph.point(p.center);
            let sunny = daylight && !p.covered && graph.sun(cage, center);
            let novelty = if Some(p.center) == self.last_perch {
                0.
            } else {
                0.15 + self.effects.curiosity
            };
            let exposure = (self.effects.exposed() - 1.) * if p.covered { -2. } else { 2. };
            let heat = if sunny && self.activity == Activity::Bask {
                0.45
            } else {
                0.
            };
            let score = rng.random_range(0.0..1.0) + novelty + exposure + heat;
            if score > best_score {
                best_score = score;
                best = Some((p, sunny));
            }
        }
        let Some((perch, sunny)) = best else {
            return false;
        };
        let center = graph.point(perch.center);
        let route = paths.route(graph, perch.center);
        let mut legs = VecDeque::from([Leg::hold(route[0].end, Motion::Approach, 0.)]);
        for pair in route.windows(2) {
            legs.push_back(Leg::walk(pair[0].end, pair[1].end, pair[1].wall));
        }
        let dwell = match species {
            "bearded_dragon" if sunny => rng.random_range(17.0..28.),
            "pond_turtle" => rng.random_range(4.0..8.),
            _ => rng.random_range(6.0..12.),
        } * self.effects.rest()
            * if perch.covered {
                1.
            } else {
                self.effects.exposed()
            };
        legs.push_back(Leg::hold(center, Motion::Pause { sunny }, dwell));
        let drop_chance = match species {
            "bearded_dragon" => 0.32,
            "pond_turtle" => 0.22,
            _ => 0.,
        };
        if rng.random_bool(drop_chance)
            && let Some(down) = descent(cage, species, perch, &paths, &ground)
        {
            legs.extend(down);
        } else {
            exit(&route, &mut legs);
        }
        self.last_perch = Some(perch.center);
        let origin = Point(x, cage.occupancy.skyline_y(x).unwrap_or(route[0].end.1));
        self.climb = Some(Trip::new(graph, species, legs, origin));
        true
    }

    pub(super) fn advance_climb(
        &mut self,
        species: &str,
        cage: &CageLayout,
        x: &mut f64,
        y: &mut f64,
        facing: &mut Dir,
        dt: f64,
        daylight: bool,
    ) {
        let Some(trip) = &mut self.climb else {
            return;
        };
        if trip.graph.as_ptr() != Rc::as_ptr(&cage.trails) {
            self.climb = None;
            self.last_perch = None;
            self.walking = false;
            if let Some(foot) = foothold(cage, species, *x) {
                (*x, *y) = foot;
            }
            return;
        }
        let leg = trip.legs[0];
        let travel = matches!(
            leg.motion,
            Motion::Approach | Motion::Walk(_) | Motion::Grip
        );
        self.walking = travel;
        let pace = self.effects.pace();
        let moving = (leg.end.0 - trip.origin.0).abs() > 0.01;
        if moving && leg.motion != Motion::Grip {
            *facing = if leg.end.0 > trip.origin.0 {
                Dir::Right
            } else {
                Dir::Left
            };
        }
        if travel {
            self.elapsed += dt * (pace - 1.);
        }
        trip.time += dt;
        let seconds = if leg.motion == Motion::Grip && (self.gait.dragon || self.gait.turtle) {
            trip.grip_seconds(self.gait.dragon) / pace
        } else if travel {
            let speed = if species == "pond_turtle" { 31. } else { 44. };
            let factor = if leg.motion == Motion::Grip { 0.7 } else { 1. };
            trip.origin.distance(leg.end) / (speed * factor * pace)
        } else if matches!(leg.motion, Motion::Pause { .. })
            && daylight == (species == "leopard_gecko")
        {
            leg.seconds.min(1.5)
        } else {
            leg.seconds
        };
        let t = (trip.time / seconds.max(0.001)).clamp(0., 1.);
        let mut p = leg.position(trip.origin, t);
        if leg.motion == Motion::Approach {
            p.1 = cage.occupancy.skyline_y(p.0).unwrap_or(*y);
        }
        if matches!(leg.motion, Motion::Walk(_) | Motion::Approach) {
            self.gait.step(*facing, dt, false);
            let distance = if leg.motion == Motion::Approach {
                (p.0 - *x).abs()
            } else {
                p.distance(Point(*x, *y))
            };
            self.gait.travel(distance, super::body_size(species) as f64);
        } else {
            self.gait.reset();
        }
        (*x, *y) = (p.0, p.1);
        if species == "bearded_dragon" {
            let hot = daylight && matches!(leg.motion, Motion::Pause { sunny: true });
            self.warming = (self.warming + if hot { 0.065 * dt } else { -0.04 * dt }).clamp(0., 1.);
        }
        if t >= 1. {
            // Carry the fractional tick through an internal wall socket.
            let continuing = leg.motion == Motion::Grip && trip.legs.get(1).is_some_and(|next| {
                next.motion == Motion::Grip
                    && (next.end.1 < leg.end.1) == (leg.end.1 < trip.origin.1)
            });
            trip.time = if continuing { (trip.time - seconds).max(0.) } else { 0. };
            trip.origin = leg.end;
            trip.legs.pop_front();
            if let Some(next) = trip.legs.front()
                && next.motion == Motion::Grip
                && let Some(dir) = cage.trails.rock_facing(trip.origin, next.end)
            {
                *facing = dir;
            }
            self.walking = trip.legs.front().is_some_and(|next| {
                matches!(
                    next.motion,
                    Motion::Approach | Motion::Walk(_) | Motion::Grip
                )
            });
            if trip.legs.is_empty() {
                self.climb = None;
                return;
            }
        }
        trip.update_contact(*y, self.gait.turtle, self.gait.dragon, dt);
    }
}

fn ground_range(cage: &CageLayout, species: &str, x: f64) -> RangeInclusive<f64> {
    let limit = |direction| {
        ground_steps(cage, species, x, direction)
            .last()
            .map_or(x, |p| p.0)
    };
    limit(-1.)..=limit(1.)
}
