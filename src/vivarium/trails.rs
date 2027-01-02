//! Back-plane climbing routes. Only authored sockets connect; silhouettes may cross.
use super::{CageLayout, Framebuffer, VivariumConfig, habitat, layout::PlacedInstance};
use std::collections::VecDeque;

pub(super) const PARTS: &[(&str, &str, &str)] = &[
    ("climbing_log", "long_bough", "Climbing log"),
    ("climbing_perch", "willow_fork", "Canopy perch"),
    ("climbing_trunk", "cholla", "Climbing trunk"),
];

pub(super) const ROCK_PADDING: f64 = 6.;

pub(super) fn is_rock(id: &str) -> bool {
    matches!(id, "sandstone_cliff" | "slate_outcrop")
}

pub(super) fn is_part(id: &str) -> bool {
    is_rock(id) || PARTS.iter().any(|(key, _, _)| *key == id)
}

const SNAP: f64 = 14.;
const SPECIES: [&str; 3] = ["bearded_dragon", "pond_turtle", "leopard_gecko"];

#[derive(Debug, Copy, Clone, PartialEq)]
pub(super) struct Point(pub f64, pub f64);
impl Point {
    pub fn between(self, to: Self, t: f64) -> Self {
        Self(self.0 + (to.0 - self.0) * t, self.1 + (to.1 - self.1) * t)
    }
    pub fn distance(self, to: Self) -> f64 {
        (self.0 - to.0).hypot(self.1 - to.1)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Step {
    pub end: Point,
    pub wall: bool,
}

#[derive(Debug)]
struct Edge {
    ends: [usize; 2],
    wall: bool,
    allowed: u8,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Perch {
    pub center: usize,
    pub ends: [usize; 2],
    pub covered: bool,
    // On a rock, ends[1] is the lip directly above this floor socket.
    rock_foot: Option<usize>,
}

#[derive(Debug, Default)]
pub(super) struct Network {
    points: Vec<Point>,
    links: Vec<Vec<usize>>,
    edges: Vec<Edge>,
    roots: Vec<usize>,
    pub perches: Vec<Perch>,
    connected: Vec<u8>,
}

#[derive(Debug)]
pub(super) struct Paths {
    parents: Vec<Option<(usize, bool)>>,
}

impl Paths {
    pub fn reaches(&self, node: usize) -> bool {
        self.parents[node].is_some()
    }

    /// Includes the floor junction. Reversing the same edges is always legal.
    pub fn route(&self, graph: &Network, mut node: usize) -> Vec<Step> {
        let mut steps = vec![];
        while let Some((prev, wall)) = self.parents[node] {
            steps.push(Step {
                end: graph.point(node),
                wall,
            });
            if prev == node {
                break;
            }
            node = prev;
        }
        steps.reverse();
        steps
    }
}

fn mask(species: &str) -> u8 {
    SPECIES
        .iter()
        .position(|s| *s == species)
        .map_or(0, |i| 1 << i)
}

fn floor_at(cage: &CageLayout, x: f64) -> Option<f64> {
    cage.occupancy.skyline_y(x)
}

pub(super) fn fits(cage: &CageLayout, species: &str, p: Point, min_height: f64) -> bool {
    let (margin, h) = habitat::clearance(species, cage.inner.w);
    let h = h.max(min_height);
    let i = cage.inner;
    if p.0 < i.x as f64 + margin
        || p.0 > (i.x + i.w) as f64 - margin
        || p.1 < i.y as f64 + h
        || p.1 > (i.y + i.h) as f64
        || cage.depth_at(p.0, p.1) > 1.
        || floor_at(cage, p.0).is_none_or(|y| y + 3. < p.1)
    {
        return false;
    }
    !cage
        .placed
        .iter()
        .filter(|part| matches!(part.part_id.as_str(), "basking_lamp" | "uvb_tube"))
        .any(|part| {
            let q = part.pose;
            p.0 + margin > q.left
                && p.0 - margin < q.left + q.sw
                && p.1 - h < q.top + q.sh
                && p.1 > q.top
        })
}

fn clear_path(cage: &CageLayout, species: &str, start: Point, end: Point, height: f64) -> bool {
    let n = start.distance(end).ceil().max(1.) as usize;
    (0..=n).all(|j| {
        let p = start.between(end, j as f64 / n as f64);
        fits(cage, species, p, height)
            && (species != "leopard_gecko"
                || floor_at(cage, p.0).is_some_and(|ground| ground - p.1 <= 105.))
    })
}

fn covered(cage: &CageLayout, p: Point) -> bool {
    cage.placed.iter().any(|part| {
        if !matches!(
            part.part_id.as_str(),
            "fern" | "rosette" | "aloe" | "desert_grass" | "reed_clump"
        ) {
            return false;
        }
        let q = part.pose;
        let (x, y) = q.cage_to_part(p.0, p.1 - 24.);
        (0.0..=q.sw / q.scale).contains(&x) && (0.0..=q.sh / q.scale).contains(&y)
    })
}

impl Network {
    pub fn point(&self, node: usize) -> Point {
        self.points[node]
    }

    pub fn build(cage: &CageLayout) -> Self {
        let mut graph = Self::default();
        // Snap wood to the painted shelf, never the other way around.
        for part in cage.placed.iter().filter(|p| is_rock(&p.part_id)) {
            graph.add_rock(cage, part);
        }
        for part in &cage.placed {
            graph.add(cage, part);
        }
        if graph.points.is_empty() {
            return graph;
        }
        graph.connected = vec![0; graph.points.len()];
        for species in SPECIES {
            let paths = graph.all_paths(species);
            for (node, value) in graph.connected.iter_mut().enumerate() {
                if paths.reaches(node) {
                    *value |= mask(species);
                }
            }
        }
        graph
    }

    fn socket(&mut self, cage: &CageLayout, mut point: Point) -> usize {
        let root = floor_at(cage, point.0).filter(|y| (point.1 - y).abs() <= SNAP);
        if let Some(y) = root {
            point.1 = y;
        }
        if let Some((i, _)) = self
            .points
            .iter()
            .enumerate()
            .filter(|(_, p)| point.distance(**p) <= SNAP)
            .min_by(|(_, a), (_, b)| point.distance(**a).total_cmp(&point.distance(**b)))
        {
            return i;
        }
        let index = self.node(point);
        if root.is_some() {
            self.roots.push(index);
        }
        index
    }

    fn node(&mut self, point: Point) -> usize {
        let index = self.points.len();
        self.points.push(point);
        self.links.push(vec![]);
        index
    }

    fn link(&mut self, ends: [usize; 2], wall: bool, allowed: u8) {
        let index = self.edges.len();
        for id in ends {
            self.links[id].push(index);
        }
        self.edges.push(Edge {
            ends,
            wall,
            allowed,
        });
    }

    fn add_rock(&mut self, cage: &CageLayout, part: &PlacedInstance) {
        let pose = part.pose;
        let point = |x, y| {
            let (u, v) = pose.part_to_cage(x, y);
            Point(u, v)
        };
        // Both 290 x 185 paintings share a shelf and a broad face. The grip
        // is inset from the edge to support the outer claws in either facing.
        let tip = point(17., 15.);
        let rest = point(108., 15.);
        let lip = point(191., 15.);
        let mut base = point(191., 185. - ROCK_PADDING);
        let ground = floor_at(cage, base.0).filter(|y| (base.1 - y).abs() <= 10.);
        if let Some(y) = ground {
            base.1 = y;
        }
        let mut allowed = 0;
        if ground.is_some() && pose.angle_deg.abs() <= 3. {
            // The face and shelf are a single round trip. An attached branch
            // must not make a flooded, undersized or obstructed rock usable.
            // Only the part of the rim pose above the shelf needs headroom.
            for (species, headroom) in [("bearded_dragon", 0.), ("pond_turtle", 149.)] {
                let (margin, _) = habitat::clearance(species, cage.inner.w);
                // The narrowest solid band of the face is 238 pixels wide.
                if 119. * pose.scale >= margin
                    && clear_path(cage, species, base, lip, headroom)
                    && clear_path(cage, species, lip, tip, 0.)
                {
                    allowed |= mask(species);
                }
            }
        }
        let [foot, top, center, end] = [base, lip, rest, tip].map(|p| self.node(p));
        self.link([foot, top], true, allowed);
        self.link([top, center], false, allowed);
        self.link([center, end], false, allowed);
        if allowed != 0 {
            self.roots.push(foot);
            self.perches.push(Perch {
                center,
                ends: [end, top],
                covered: covered(cage, rest),
                rock_foot: Some(foot),
            });
        }
    }

    fn add(&mut self, cage: &CageLayout, part: &PlacedInstance) {
        let pose = part.pose;
        // Contact lines in the original prop's logical coordinates.
        let (a, b) = match part.part_id.as_str() {
            "climbing_log" => ((10., 81.), (425., 6.)),
            "climbing_trunk" => ((0., 33.), (298., 33.)),
            "climbing_perch" => ((7., 29.), (270., 29.)),
            _ => return,
        };
        let transform = |(x, y)| {
            let (u, v) = pose.part_to_cage(x, y);
            Point(u, v)
        };
        let (a, b) = (transform(a), transform(b));
        let ids = [a, a.between(b, 0.5), b].map(|p| self.socket(cage, p));
        let wall = part.part_id == "climbing_trunk";
        let perch = part.part_id == "climbing_perch";
        let dx = (b.0 - a.0).abs();
        let dy = (b.1 - a.1).abs();
        let valid = if wall {
            dx <= dy * 0.12
        } else if perch {
            dy <= dx * 0.16
        } else {
            dy <= dx * 0.65
        };
        for ends in [[ids[0], ids[1]], [ids[1], ids[2]]] {
            let [start, end] = ends.map(|i| self.point(i));
            let mut allowed = 0;
            for species in SPECIES {
                if !valid || (wall && species == "leopard_gecko") {
                    continue;
                }
                let height = match (species, wall) {
                    ("bearded_dragon", true) => 276.,
                    ("pond_turtle", true) => 149.,
                    _ => 0.,
                };
                if clear_path(cage, species, start, end, height) {
                    allowed |= mask(species);
                }
            }
            self.link(ends, wall, allowed);
        }
        if perch && valid && !self.roots.contains(&ids[1]) {
            self.perches.push(Perch {
                center: ids[1],
                ends: [ids[0], ids[2]],
                covered: covered(cage, self.point(ids[1])),
                rock_foot: None,
            });
        }
    }

    /// Face into the shelf on ascent and turn before backing down the same face.
    pub fn rock_facing(&self, from: Point, to: Point) -> Option<crate::behavior::Dir> {
        use crate::behavior::Dir;
        self.perches.iter().find_map(|p| {
            let foot = self.point(p.rock_foot?);
            let lip = self.point(p.ends[1]);
            if (from, to) != (foot, lip) && (from, to) != (lip, foot) {
                return None;
            }
            Some(if self.point(p.center).0 < lip.0 {
                Dir::Left
            } else {
                Dir::Right
            })
        })
    }

    fn search(&self, species: &str, roots: impl Iterator<Item = usize>) -> Paths {
        let mut parents = vec![None; self.points.len()];
        let mut queue = VecDeque::new();
        for i in roots {
            parents[i] = Some((i, false));
            queue.push_back(i);
        }
        let bit = mask(species);
        while let Some(i) = queue.pop_front() {
            for &e in &self.links[i] {
                let edge = &self.edges[e];
                if edge.allowed & bit == 0 {
                    continue;
                }
                let [a, b] = edge.ends;
                let to = if a == i { b } else { a };
                if parents[to].is_none() {
                    parents[to] = Some((i, edge.wall));
                    queue.push_back(to);
                }
            }
        }
        Paths { parents }
    }

    /// Prefer a type of entrance so longer ramps sometimes win over a trunk.
    pub fn paths(
        &self,
        species: &str,
        range: std::ops::RangeInclusive<f64>,
        prefer_wall: bool,
    ) -> Paths {
        let reachable =
            |&i: &usize| self.connected[i] & mask(species) != 0 && range.contains(&self.point(i).0);
        let preferred = |&i: &usize| {
            self.links[i].iter().any(|&e| {
                let edge = &self.edges[e];
                edge.allowed & mask(species) != 0 && edge.wall == prefer_wall
            })
        };
        let roots = self.roots.iter().copied().filter(reachable);
        let mut paths = self.search(species, roots.clone().filter(preferred));
        if !self
            .perches
            .iter()
            .any(|p| paths.reaches(p.center) && self.can_rest(*p, species))
        {
            paths = self.search(species, roots);
        }
        paths
    }

    pub fn all_paths(&self, species: &str) -> Paths {
        self.search(species, self.roots.iter().copied())
    }

    pub fn can_rest(&self, perch: Perch, species: &str) -> bool {
        // A connection into the middle is not enough if the animal cannot
        // stand on the perch on both sides of that contact.
        let bit = mask(species);
        self.connected[perch.center] & bit != 0
            && perch.ends.iter().all(|end| {
                self.links[perch.center].iter().any(|&i| {
                    let e = &self.edges[i];
                    e.ends.contains(end) && e.allowed & bit != 0
                })
            })
    }

    pub fn nearby(&self, species: &str, x: f64, y: f64) -> Option<Perch> {
        self.perches
            .iter()
            .copied()
            .filter(|p| {
                let center = self.point(p.center);
                let radius = center.distance(self.point(p.ends[0])).min(85.);
                self.can_rest(*p, species)
                    && (x - center.0).abs() <= radius
                    && (y - center.1).abs() <= 42.
            })
            .min_by(|a, b| {
                let d = |p: &Perch| self.point(p.center).distance(Point(x, y));
                d(a).total_cmp(&d(b))
            })
    }

    pub fn free_tip(&self, perch: Perch, species: &str) -> Option<Point> {
        let tip = perch.ends.into_iter().find(|&id| {
            self.links[id].len() == 1 && self.edges[self.links[id][0]].allowed & mask(species) != 0
        })?;
        Some(self.point(tip))
    }

    /// Intersect a vertical ray with a branch. A blocked or disconnected limb
    /// can cast a shadow or obstruct a fall without becoming a landing.
    pub fn intersections(&self, x: f64) -> impl Iterator<Item = (usize, f64)> + '_ {
        self.edges.iter().filter_map(move |edge| {
            let [a, b] = edge.ends.map(|i| self.point(i));
            if edge.wall || (a.0 - b.0).abs() < 0.01 {
                return None;
            }
            let t = (x - a.0) / (b.0 - a.0);
            (0.0..=1.)
                .contains(&t)
                .then(|| (edge.ends[0], a.between(b, t).1))
        })
    }

    pub fn sun(&self, cage: &CageLayout, p: Point) -> bool {
        !self.intersections(p.0).any(|(_, y)| y < p.1 - 8.)
            && cage.lamps.iter().any(|lamp| {
                let d = p.1 - lamp.origin.1;
                d >= 0.
                    && (p.0 - lamp.origin.0).abs()
                        <= lamp.aperture + d * (lamp.angle as f64 * 0.5).to_radians().tan()
            })
    }

    pub fn outline(&self, fb: &mut Framebuffer, cfg: &VivariumConfig) {
        let sx = fb.w as f64 / cfg.logical_w as f64;
        let sy = fb.h as f64 / cfg.logical_h as f64;
        let mut dot = |p: Point, r: f64, color: [u8; 4]| {
            let (x, y) = ((p.0 * sx).round() as i32, (p.1 * sy).round() as i32);
            let radius = (cfg.backing_scale * r).round().max(1.) as i32;
            for j in (y - radius).max(0)..=(y + radius).min(fb.h as i32 - 1) {
                for i in (x - radius).max(0)..=(x + radius).min(fb.w as i32 - 1) {
                    if (i - x).pow(2) + (j - y).pow(2) <= radius * radius {
                        let k = 4 * (j * fb.w as i32 + i) as usize;
                        fb.rgba[k..k + 4].copy_from_slice(&color);
                    }
                }
            }
        };
        for edge in &self.edges {
            let [i, j] = edge.ends;
            let live = self.connected[i] & self.connected[j] & edge.allowed != 0;
            let (a, b) = (self.point(i), self.point(j));
            let n = (a.distance(b) * sx.max(sy)).ceil().max(1.) as usize;
            for t in 0..=n {
                if live || t % 12 < 6 {
                    dot(
                        a.between(b, t as f64 / n as f64),
                        1.3,
                        if live {
                            [55, 240, 188, 255]
                        } else {
                            [255, 160, 50, 255]
                        },
                    );
                }
            }
        }
        for &p in &self.points {
            dot(p, 4., [33, 50, 54, 255]);
            dot(p, 2.5, [255, 255, 255, 255]);
        }
    }
}
