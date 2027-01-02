//! The painted claws define the pose. Advance by distance on the support,
//! without changing its route, the host window or the physics position.
use crate::{
    behavior::{Side, State},
    config::Config,
    sprite_map::SpriteRef,
};

// One reviewed 13 px step is 12 px in the 512-wide runtime coordinate system.
const UNIT: f64 = 12. / 13.;
const RISE: [f64; 6] = [0., 8., 20., 34., 52., 68.];
const LOWER: [f64; 6] = [0., 10., 21., 38., 54., 68.];
const FLOOR: f64 = 420.;
const LIP: f64 = 100.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    group: &'static str,
    index: Option<usize>,
    // Fraction of the image width and distances from the top of the route.
    x: f64,
    pub bottom: f64,
    center: f64,
}

impl Pose {
    fn at(name: &'static str, x: f64, width: f64, h: f64, bottom: f64) -> Self {
        Self {
            group: name,
            index: None,
            x: x / width,
            bottom,
            center: bottom - h * 0.5,
        }
    }

    pub fn sprite(self, mirror: bool) -> SpriteRef {
        let name = match self.index {
            Some(n) => format!("s-hang-{}-{n}", self.group),
            None => self.group.into(),
        };
        SpriteRef { name, mirror }
    }
    pub fn grip_x(self, width: u32, mirror: bool) -> f64 {
        // A perch path meets its next leg at the same point. Once all four
        // feet are on top, bring the hips over that point before walking.
        // Free Roam instead uses the manifest's fixed window-edge anchors.
        let x = match self.group {
            "s-hang-clear" => 423. / 756.,
            "s-hang-sweep" => 336. / 1073.,
            _ => self.x,
        };
        width as f64 * if mirror { 1. - x } else { x }
    }
}

fn base(height: f64, t: f64) -> Pose {
    if t < 0.5 {
        Pose::at("s-hang-plant", 75., 1022., 523., height + 22.)
    } else {
        Pose::at("s-hang-hook", 205., 732., 732., height + 61.)
    }
}

// The final three drawings transfer the hind feet, then the hanging tail.
fn rim(t: f64) -> Pose {
    match (t.clamp(0., 1.) * 5.) as usize {
        0 => Pose::at("s-hang-corner", 178., 498., 886., 583.),
        1 => Pose::at("f-hang-corner", 178., 498., 886., 583.),
        2 => Pose::at("s-hang-pull", 277., 542., 812., 485.),
        3 => Pose::at("s-hang-clear", 555., 756., 756., 442.),
        _ => Pose::at("s-hang-sweep", 542., 1073., 480., 173.),
    }
}

fn travel(n: usize, up: bool) -> f64 {
    (n / 6) as f64 * 80. + if up { RISE[n % 6] } else { LOWER[n % 6] }
}

// Count from the floor in either direction. On descent the last drawing
// is down-07. A shortened path must end on the matching bent-tail drawing.
fn offset(n: usize, up: bool) -> f64 {
    if up {
        return travel(n, true);
    }
    let end = n.div_ceil(6) * 6;
    travel(end, false) - travel(end - n, false)
}
fn steps(run: f64, up: bool) -> usize {
    let start = (run.max(0.) / 80.).floor() as usize * 6;
    (start..start + 6)
        .find(|&i| run < (offset(i, up) + offset(i + 1, up)) * 0.5)
        .unwrap_or(start + 6)
}

fn climb(height: f64, n: usize, up: bool) -> Pose {
    let (group, index) = match (up, n < 17) {
        (true, true) => ("entry", n),
        (false, true) => ("exit", n),
        (true, false) => ("wall", n % 12),
        (false, false) => ("down", (18 - n % 12) % 12),
    };
    let pivot = height - (FLOOR + offset(n, up)) * UNIT;
    let mut pose = Pose::at(
        group,
        277.,
        if n < 17 { 665. } else { 554. },
        932.,
        pivot + 641.,
    );
    pose.index = Some(index);
    pose
}

// Durations are in frames of the 60 Hz reference film. A longer wall
// repeats the climbing cycle without stretching the mount or the transfer.
struct Climb {
    end: usize,
    stride: f64,
    brace: f64,
    up: bool,
}

impl Climb {
    fn new(height: f64, up: bool) -> Self {
        let end = steps(height / UNIT - FLOOR - LIP, up);
        let tall = ((height / UNIT - 600.) / 300.).clamp(0., 1.);
        Self {
            end,
            stride: (7. + 3. * tall).round(),
            brace: if end < 4 {
                0.
            } else {
                (16. + 17. * tall).round()
            },
            up,
        }
    }

    fn wall_ticks(&self) -> f64 {
        (self.end + 1) as f64 * self.stride + self.brace
    }

    fn ticks(&self) -> f64 {
        self.wall_ticks() + if self.up { 25. } else { 28. }
    }

    // Ascend from the planted feet. Descend from the highest grip and
    // finish on the matching bent-tail drawing before touching the floor.
    fn pose(&self, height: f64, tick: f64) -> Pose {
        let mut t = tick;
        if self.up {
            if t < 25. {
                return base(height, if t < 13. { 0. } else { 1. });
            }
            t -= 25.;
        } else if t >= self.wall_ticks() {
            return base(height, if t < self.wall_ticks() + 14. { 1. } else { 0. });
        }
        let mid = (self.end / 2) as f64 * self.stride;
        t -= (t - mid).clamp(0., self.brace);
        let i = ((t / self.stride) as usize).min(self.end);
        climb(height, if self.up { i } else { self.end - i }, self.up)
    }
}

const TRANSFER: f64 = 55.;

fn low(height: f64) -> bool {
    height / UNIT < FLOOR + LIP - 30.
}

pub fn trunk_seconds(height: f64, up: bool) -> f64 {
    if low(height) {
        return 33. / 60.;
    }
    (Climb::new(height, up).ticks() + TRANSFER) / 60.
}

pub fn trunk(height: f64, t: f64, up: bool) -> Pose {
    let t = t.clamp(0., 1.);
    if low(height) {
        return rim(0.4 + (if up { t } else { 1. - t }) * 0.6);
    }
    let motion = Climb::new(height, up);
    let tick = t * (motion.ticks() + TRANSFER);
    if up && tick >= motion.ticks() {
        rim((tick - motion.ticks()) / TRANSFER)
    } else if !up && tick < TRANSFER {
        rim(1. - tick / TRANSFER)
    } else {
        motion.pose(height, if up { tick } else { tick - TRANSFER })
    }
}

pub fn corner(state: &State, side: Side, cfg: &Config) -> Option<(SpriteRef, f64)> {
    let t = match state {
        State::CornerRest { lying, .. } => {
            let name = if *lying { "f-lie" } else { "f-sit" };
            return Some((
                SpriteRef {
                    name: name.into(),
                    mirror: side == Side::Left,
                },
                0.,
            ));
        }
        State::CornerTransitionSide {
            elapsed, going_up, ..
        } => {
            let p = elapsed / cfg.corner.side_corner_secs.max(0.001);
            if *going_up { 0.2 * p } else { 1. - 0.2 * p }
        }
        State::CornerTransitionFront {
            elapsed, going_up, ..
        } => {
            let p = elapsed / cfg.corner.front_corner_secs.max(0.001);
            if *going_up { 0.2 + 0.8 * p } else { 1. - p }
        }
        _ => return None,
    };
    Some((rim(t).sprite(side == Side::Left), 0.))
}

// Window entry and the corner transfer have their own states. A pet
// catching a wall midway starts at its current height.
fn wall_bottom(height: f64, origin: f64, up: bool) -> f64 {
    if up && (height - origin - 466.).abs() >= 8. {
        (origin - 175. + FLOOR * UNIT).min(height)
    } else {
        height
    }
}

pub fn wall_seconds(height: f64, origin: f64, up: bool) -> f64 {
    let bottom = wall_bottom(height, origin, up);
    let motion = Climb::new(bottom, up);
    let ticks = if up {
        motion.wall_ticks()
    } else {
        motion.ticks()
    };
    ticks / 60.
}

pub fn wall(height: f64, origin: f64, y: f64, up: bool, entry: Option<f64>) -> Pose {
    if up
        && (height - origin - 466.).abs() < 8.
        && height >= FLOOR * UNIT
        && let Some(t) = entry
    {
        return base(height, t);
    }
    let bottom = wall_bottom(height, origin, up);
    if bottom / UNIT < FLOOR + LIP {
        return rim(0.4);
    }
    let motion = Climb::new(bottom, up);
    let tick = if up {
        25. + (1. - y / origin.max(1.)).clamp(0., 1.) * motion.wall_ticks()
    } else {
        ((y - origin) / (height - origin).max(1.)).clamp(0., 1.) * motion.ticks()
    };
    motion.pose(bottom, tick)
}

pub fn window_sprite(pose: Pose, side: Side, y: f64, scale: f64) -> (SpriteRef, f64) {
    (pose.sprite(side == Side::Left), (pose.center - y) * scale)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        behavior::{Dir, Surface},
        gait::Gait,
        manifest::Manifest,
        physics::WinInfo,
        turtle_motion::Wall,
    };
    use std::collections::HashSet;

    fn pack() -> Manifest {
        toml::from_str(include_str!("../assets/bearded_dragon/manifest.toml")).unwrap()
    }

    #[test]
    fn incomplete_packs_keep_the_legacy_sequences() {
        let mut m = pack();
        assert!(m.has_dragon_motion() && !m.has_turtle_motion());
        assert_eq!(m.sprites.len(), 102);
        for id in [
            "s-hang-down-11",
            "s-hang-exit-16",
            "s-hang-clear",
            "s-stand-close",
            "s-walk-11",
        ] {
            let info = m.sprites.remove(id).unwrap();
            assert!(!m.has_dragon_motion());
            m.sprites.insert(id.into(), info);
        }
        m.animations.remove("descend");
        assert!(!m.has_dragon_motion());
    }

    #[test]
    fn the_last_step_absorbs_short_remainders_at_every_rate() {
        for fps in [10, 15, 30, 60, 120] {
            for dir in [Dir::Right, Dir::Left] {
                for (goal, count, seconds) in [
                    (50., 0, 0.65),
                    (115., 0, 1.38),
                    (160., 0, 1.90),
                    (190., 0, 2.27), // Finish the short remainder without another pause.
                    (300., 1, 6.05),
                    (600., 3, 14.58),
                ] {
                    let mut gait = Gait::default();
                    gait.dragon = true;
                    let mut x = 0.;
                    let mut ticks = 0;
                    let mut stops = 0;
                    let mut paused = false;
                    let dt = 1. / fps as f64;
                    while goal - x > 1. {
                        let step = gait.approach(dir, dt, "bearded_dragon", goal - x, 44.) * 44.;
                        assert!((-1e-8..=88. * dt + 1e-8).contains(&step));
                        x += step;
                        if step == 0. && !paused {
                            stops += 1;
                            assert!((x - 179.52 * stops as f64).abs() < 1e-8);
                        }
                        paused = step == 0.;
                        ticks += 1;
                        assert!(ticks <= fps * 18);
                    }
                    assert_eq!(stops, count, "{fps}, {goal}");
                    assert!((ticks as f64 * dt - seconds).abs() < dt + 0.01);
                    gait.reset();
                    assert!(gait.dragon);
                    assert_eq!(gait.step(dir, dt, false), dt);
                }
            }
        }
    }

    #[test]
    fn long_walk_never_rewinds_at_a_bout_boundary() {
        for fps in [10, 15, 30, 60, 120] {
            let mut g = Gait::default();
            g.dragon = true;
            let dt = 1. / fps as f64;
            let mut sum = 0.;
            for _ in 0..fps * 23 {
                let t = g.ground_step(Dir::Right, dt, "bearded_dragon");
                assert!(
                    (-1e-10..=2. * dt + 1e-10).contains(&t),
                    "{fps} fps advanced by {t}"
                );
                sum += t;
            }
            assert!((sum - 5. * 4.08).abs() < 1e-8);
        }
    }

    #[test]
    fn desktop_walks_hold_the_hips_down_without_advancing_the_stride() {
        let animations = pack().animations;
        for floor in [
            Surface::Desktop { x: 200. },
            Surface::WindowTop {
                win_id: 1,
                x_local: 200.,
            },
        ] {
            for dir in [Dir::Left, Dir::Right] {
                let walk = State::Walking {
                    dir,
                    frame: 0,
                    frame_elapsed: 0.,
                };
                for fps in [10, 15, 30, 60, 120] {
                    let mut g = Gait::default();
                    g.dragon = true;
                    let dt = 1. / fps as f64;
                    let mut held = 0;
                    for frame in 1..=46 * fps / 10 {
                        let (step, _) =
                            g.desktop_step(&walk, &floor, &animations, "bearded_dragon", dt);
                        let before = g.tick(&animations["walk"]);
                        g.travel(step * 44., 152.);
                        if frame > 22 * fps / 10 {
                            assert!(step.abs() < 1e-8);
                            assert_eq!(g.tick(&animations["walk"]), before);
                        }
                        if g.posture(dir).is_some_and(|p| p.name == "s-pause") {
                            held += 1;
                        }
                    }
                    assert!((held as f64 * dt - 125. / 60.).abs() <= dt);
                    let (step, _) =
                        g.desktop_step(&walk, &floor, &animations, "bearded_dragon", dt);
                    assert!(step > 0. && g.posture(dir).is_none());
                }
            }
        }
    }

    #[test]
    fn settling_during_a_pause_never_replays_the_lowering_frames() {
        for dir in [Dir::Left, Dir::Right] {
            for pause in [0.18, 1.20, 2.24] {
                let mut g = Gait::default();
                g.dragon = true;
                g.ground_step(dir, 2.2 + pause, "bearded_dragon");
                assert_eq!(g.posture(dir).unwrap().name, "s-pause");
                assert_eq!(g.stop_pose(dir).unwrap().name, "s-pause");
                for _ in 0..20 {
                    g.settle(1. / 60.);
                    assert_eq!(g.rest_pose(dir, true, 0.).unwrap().name, "s-pause");
                }
                g.settle(0.1);
                assert_eq!(g.rest_pose(dir, true, 0.).unwrap().name, "s-sit");
            }
        }
    }

    #[test]
    fn travel_and_rest_use_distinct_postures() {
        let mut g = Gait::default();
        g.dragon = true;
        let dir = Dir::Left;
        g.ground_step(dir, 2.2, "bearded_dragon");
        let mut poses = vec![];
        for _ in 0..143 {
            assert!(g.ground_step(dir, 1. / 60., "bearded_dragon").abs() < 1e-8);
            poses.push(g.posture(dir).unwrap().name);
        }
        poses.dedup();
        assert_eq!(
            poses,
            [
                "s-brake-1",
                "s-brake-2",
                "s-push",
                "s-lower",
                "s-pause",
                "s-lower",
                "s-push",
                "s-brake-2",
                "s-brake-1"
            ]
        );
        g.ground_step(dir, 0.3, "bearded_dragon");
        poses.clear();
        for _ in 0..70 {
            g.settle(1. / 60.);
            if let Some(p) = g.rest_pose(dir, true, 0.) {
                poses.push(p.name);
            }
        }
        poses.dedup();
        assert_eq!(
            poses,
            [
                "s-brake-1",
                "s-brake-2",
                "s-push",
                "s-lower",
                "s-pause",
                "s-sit",
                "s-settle"
            ]
        );
    }

    #[test]
    fn both_directions_plant_the_claws_before_loading_them() {
        let m = pack();
        for fps in [10, 15, 30, 60] {
            let mut seen = HashSet::new();
            for up in [false, true] {
                for i in 0..=fps * 18 {
                    let t = i as f64 / (fps * 18) as f64;
                    let p = trunk(1240. * UNIT, t, up);
                    assert!((p.grip_x(378, false) + p.grip_x(378, true) - 378.).abs() < 1e-7);
                    let id = p.sprite(false).name;
                    assert!(m.sprites.contains_key(&id));
                    seen.insert(id);
                    assert!(trunk(120., t, up).index.is_none());
                }
                for n in 0..54 {
                    let p = climb(1240. * UNIT, n, up);
                    let q = climb(1240. * UNIT, n + 1, up);
                    let shift = if up {
                        travel(n + 1, true) - travel(n, true)
                    } else {
                        travel(54 - n, false) - travel(53 - n, false)
                    };
                    assert!((p.bottom - q.bottom - shift * UNIT).abs() < 1e-6);
                }
            }
            assert_eq!(seen.len(), 65, "{fps} fps");
        }
    }

    #[test]
    fn climbing_up_a_window_starts_at_the_floor_and_never_rewinds() {
        let height = 1240. * UNIT;
        let origin = height - 466.;
        for rate in [10, 15, 30, 60] {
            let seconds = wall_seconds(height, origin, true);
            let mut last = wall(height, origin, origin, true, None);
            assert_eq!((last.group, last.index), ("entry", Some(0)));
            for i in 1..=(seconds * rate as f64).ceil() as usize {
                let y = origin * (1. - i as f64 / (seconds * rate as f64)).max(0.);
                let pose = wall(height, origin, y, true, None);
                assert!(pose.center <= last.center);
                last = pose;
            }
            assert_eq!(last, climb(height, 54, true));
        }
    }

    #[test]
    fn window_motion_and_pauses_do_not_move_the_grip() {
        for size in [120., 240.] {
            for side in [Side::Left, Side::Right] {
                for up in [false, true] {
                    let mut wall = Wall::default();
                    let mut win = WinInfo {
                        id: 7,
                        x: 300.,
                        y: 52.,
                        w: 250.,
                        h: 740.,
                    };
                    let active = if up {
                        State::ClimbingUp {
                            frame: 0,
                            frame_elapsed: 0.,
                            wall_frames: 0,
                        }
                    } else {
                        State::ClimbingDown {
                            frame: 0,
                            frame_elapsed: 0.,
                            wall_frames: 0,
                        }
                    };
                    let wait = State::WallPause {
                        elapsed: 0.,
                        duration: 2.,
                        was_climbing_up: up,
                    };
                    let mut get = |state: &State, y_local, win| {
                        wall.sample_for(
                            state,
                            &Surface::WindowWall {
                                side,
                                win_id: 7,
                                y_local,
                            },
                            &[win],
                            size,
                            &Config::default(),
                            true,
                        )
                        .unwrap()
                    };
                    get(
                        &active,
                        if up {
                            win.h - 466. * size / 512.
                        } else {
                            466. * size / 512.
                        },
                        win,
                    );
                    let pose = get(&active, 352., win);
                    assert_eq!(pose.0.mirror, side == Side::Left);
                    win.y += 120.;
                    assert_eq!(get(&wait, 352., win), pose);
                    assert_eq!(get(&active, 352., win), pose);
                }
            }
        }
    }
}
