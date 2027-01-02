//! Pond turtle keyframes. Physics chooses the route and the pace. Only the
//! displayed shoulder is quantized to the artwork, never the simulation.
use crate::{
    behavior::{Side, State, Surface},
    config::Config,
    physics::WinInfo,
    sprite_map::SpriteRef,
};

pub const HALF_HEIGHT: f64 = 336.;
const HAND: f64 = 107.;
const TAIL: f64 = 331.;
const STEP: f64 = 94.;
const UP: [f64; 6] = [0., 0., 0., 10., 53., 88.];
const DOWN: [f64; 8] = [0., 4., 18., 68., 118., 149., 166., 160.];
const BASE: [f64; 5] = [159., 110., 58., 20., 3.];
const RIM: [f64; 4] = [-33., -89., -155., -201.];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Up,
    Down,
    Base,
    Rim,
}

/// Shoulder height from the top of the support in original artwork pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    part: Part,
    index: usize,
    pub y: f64,
}

impl Pose {
    pub fn grip_x(self, width: u32, mirror: bool) -> f64 {
        let ratio = match self.part {
            Part::Rim => 280. / 648.,
            Part::Base => 20. / 656.,
            _ => 20. / 416.,
        };
        width as f64 * if mirror { 1. - ratio } else { ratio }
    }
    pub fn sprite(self, mirror: bool) -> SpriteRef {
        let group = match self.part {
            Part::Up => "wall",
            Part::Down => "down",
            Part::Base => "base",
            Part::Rim => "rim",
        };
        SpriteRef {
            name: format!("s-hang-{group}-{}", self.index),
            mirror,
        }
    }

    fn base(tick: f64, up: bool, height: f64) -> Self {
        let i = frame(tick, &[7., 13., 20., 26., BASE_TICKS]);
        let i = if up { i } else { BASE.len() - 1 - i };
        Self {
            part: Part::Base,
            index: i,
            y: height - TAIL + BASE[i],
        }
    }
    fn rim(tick: f64, up: bool) -> Self {
        let i = frame(tick, &[7., 14., 20., RIM_TICKS]);
        let i = if up { i } else { RIM.len() - 1 - i };
        Self {
            part: Part::Rim,
            index: i,
            y: HAND + RIM[i],
        }
    }
}

fn frame(t: f64, ends: &[f64]) -> usize {
    ends.iter()
        .position(|&end| t + 1e-9 < end)
        .unwrap_or(ends.len() - 1)
}

// Align the last supporting hand with the lip. Start on the appropriate
// side of the cycle instead of stretching any of the fixed contacts.
fn pull(t: f64, run: f64, sparse: bool) -> Pose {
    let steps = (run / STEP).round().max(0.) as usize;
    let phase = t.clamp(0., 1.) * steps as f64;
    let remaining = steps.saturating_sub(phase.floor() as usize);
    // At 10 Hz a four-tick drawing can disappear between updates. Borrow
    // time from the longer holds within this pull, keeping its 38 ticks.
    let ends = if sparse {
        [6., 12., 18., 26., 32., 38.]
    } else {
        [8., 14., 20., 29., 33., 38.]
    };
    let i = frame(phase.fract() * 38., &ends);
    Pose {
        part: Part::Up,
        index: 6 * (remaining % 2) + i,
        y: HAND + remaining as f64 * STEP - UP[i],
    }
}

fn slide_count(run: f64) -> usize {
    (run / 188.).round().max(1.) as usize
}

// One paired descent holds the brake for 33 frames, then 22 frames.
// A single remaining slide uses the shorter brake.
fn slide_ticks(count: usize) -> f64 {
    (count / 2 * 139 + count % 2 * 64) as f64
}

fn descend(t: f64, run: f64, sparse: bool) -> Pose {
    let count = slide_count(run);
    let elapsed = t.clamp(0., 1.) * slide_ticks(count);
    let pair = ((elapsed / 139.) as usize).min((count - 1) / 2);
    let local = elapsed - pair as f64 * 139.;
    let n = pair * 2 + usize::from(local >= 75.);
    let tick = if local >= 75. { local - 75. } else { local };
    let stride = run / count as f64;
    // Alternate a short slip and a longer one. Each pair travels exactly
    // two strides, including the case with an unpaired final descent.
    let short = n % 2 == 0 && n + 1 < count;
    let long = n % 2 == 1;
    let extra = stride * 0.15;
    let start = n as f64 * stride - if long { extra } else { 0. };
    let length = stride
        + if short {
            -extra
        } else if long {
            extra
        } else {
            0.
        };
    // Give every slip drawing one sample at 10 Hz. Keep the same catch
    // time and interpolate the moving claws inside the new intervals.
    let ends = if sparse {
        [6., 12., 18., 24., 30., 36., 42., 75.]
    } else {
        [11., 18., 22., 26., 30., 35., 42., 75.]
    };
    let i = frame(tick, &ends);
    // The first two and final three drawings have locked hands. Absorb
    // distance differences only while the claws slide along the support.
    let slip = [0., 0., 0.075, 0.36, 0.74, 1., 1., 1.][i];
    let drift = if (2..=4).contains(&i) {
        let progress = (tick - ends[i - 1]) / (ends[i] - ends[i - 1]);
        (progress - 0.5) * [6., 19., 24.][i - 2]
    } else {
        0.
    };
    let y = start + DOWN[i] + (length - 160.) * slip + drift * (length / 160.);
    Pose {
        part: Part::Down,
        index: i,
        y: HAND + y,
    }
}

const BASE_TICKS: f64 = 33.;
const RIM_TICKS: f64 = 28.;

fn wall_ticks(run: f64, up: bool) -> f64 {
    if up {
        // Six poses per pull, then hold both hands on the lip.
        (run / STEP).round().max(0.) * 38. + 18.
    } else {
        slide_ticks(slide_count(run))
    }
}

fn wall_pose(tick: f64, run: f64, up: bool, sparse: bool) -> Pose {
    let total = wall_ticks(run, up);
    if up {
        pull((tick / (total - 18.).max(1.)).min(1.), run, sparse)
    } else {
        descend(tick / total, run, sparse)
    }
}

pub fn trunk_seconds(height: f64, up: bool) -> f64 {
    let run = height - TAIL - HAND;
    if run < STEP * 0.5 {
        return RIM_TICKS / 60.;
    }
    (BASE_TICKS + wall_ticks(run, up) + RIM_TICKS) / 60.
}

pub fn trunk(height: f64, t: f64, up: bool, dt: f64) -> Pose {
    let run = height - TAIL - HAND;
    let t = t.clamp(0., 1.);
    if run < STEP * 0.5 {
        return Pose::rim(t * RIM_TICKS, up);
    }
    let span = wall_ticks(run, up);
    let tick = t * (BASE_TICKS + span + RIM_TICKS);
    let base = if up { tick } else { tick - RIM_TICKS - span };
    if (up && base < BASE_TICKS) || (!up && base >= 0.) {
        return Pose::base(base, up, height);
    }
    let rim = if up { tick - BASE_TICKS - span } else { tick };
    if (up && rim >= 0.) || (!up && rim < RIM_TICKS) {
        return Pose::rim(rim, up);
    }
    wall_pose(
        tick - if up { BASE_TICKS } else { RIM_TICKS },
        run,
        up,
        dt > 1. / 12.,
    )
}

/// The same window-local start survives WallPause. Moving the host window
/// cannot add distance or change the frame. Discard it on a transfer.
#[derive(Default)]
pub struct Wall {
    start: Option<(u32, Side, bool, f64)>,
    sparse: bool,
}

impl Wall {
    pub fn reset(&mut self) {
        self.start = None;
        self.sparse = false;
    }
    // Use the same window-local origin for physics and drawing, including
    // the very first step. Entry, pauses and corner transfers keep their
    // own timers. The configured speed still scales the species cadence.
    pub fn travel_dt(
        &mut self,
        state: &State,
        surface: &Surface,
        wins: &[WinInfo],
        size: f64,
        dragon: bool,
        dt: f64,
    ) -> f64 {
        let up = match state {
            State::ClimbingUp { .. } => true,
            State::ClimbingDown { .. } => false,
            _ => return dt,
        };
        let Surface::WindowWall {
            win_id,
            side,
            y_local,
        } = *surface
        else {
            return dt;
        };
        let Some(host) = crate::physics::find_win(win_id, wins) else {
            return dt;
        };
        if size <= 0. {
            return dt;
        }
        self.sparse = dt > 1. / 12.;
        let scale = size / 512.;
        let height = host.h / scale;
        let origin = self.origin(win_id, side, up, y_local / scale);
        let distance = if up { origin } else { height - origin };
        // Baseline climbing speeds use each built-in pet's agility (0.65
        // and 0.35). Physics multiplies by the individual's actual speed.
        let (reference, seconds) = if dragon {
            (69.6, crate::dragon_motion::wall_seconds(height, origin, up))
        } else {
            let run = if up {
                origin - HAND
            } else {
                height - TAIL - HAND
            };
            let ticks = if up {
                wall_ticks(run, true)
            } else if run < STEP * 0.5 {
                RIM_TICKS
            } else {
                wall_ticks(run, false) + BASE_TICKS
            };
            (50.4, ticks / 60.)
        };
        dt * distance.max(0.) * scale / (reference * seconds)
    }

    fn origin(&mut self, win_id: u32, side: Side, up: bool, y: f64) -> f64 {
        if let Some((id, s, r, from)) = self.start
            && id == win_id
            && s == side
            && r == up
        {
            return from;
        }
        self.start = Some((win_id, side, up, y));
        y
    }

    #[cfg(test)]
    pub fn sample(
        &mut self,
        state: &State,
        surface: &Surface,
        wins: &[WinInfo],
        size: f64,
        cfg: &Config,
    ) -> Option<(SpriteRef, f64)> {
        self.sample_for(state, surface, wins, size, cfg, false)
    }

    pub fn sample_for(
        &mut self,
        state: &State,
        surface: &Surface,
        wins: &[WinInfo],
        size: f64,
        cfg: &Config,
        dragon: bool,
    ) -> Option<(SpriteRef, f64)> {
        if let Surface::WindowUpperCorner { side, .. } = surface {
            self.reset();
            if dragon {
                return crate::dragon_motion::corner(state, *side, cfg);
            }
            let t = match state {
                State::CornerTransitionSide {
                    elapsed,
                    going_up: true,
                    ..
                } => elapsed / cfg.corner.side_corner_secs.max(0.001),
                State::CornerTransitionFront {
                    elapsed,
                    going_up: false,
                    ..
                } => 1. - elapsed / cfg.corner.front_corner_secs.max(0.001),
                _ => return None,
            };
            return Some((
                Pose::rim(t * RIM_TICKS, true).sprite(*side == Side::Left),
                0.,
            ));
        }
        let Surface::WindowWall {
            win_id,
            side,
            y_local,
        } = *surface
        else {
            self.reset();
            return None;
        };
        let up = match state {
            State::ClimbingUp { .. } | State::WallEntry { .. } => true,
            State::ClimbingDown { .. } => false,
            State::WallPause {
                was_climbing_up, ..
            } => *was_climbing_up,
            _ => {
                self.reset();
                return None;
            }
        };
        let scale = size / 512.;
        if scale <= 0. {
            return None;
        }
        let Some(host) = crate::physics::find_win(win_id, wins) else {
            self.reset();
            return None;
        };
        let height = host.h / scale;
        let y = y_local / scale;
        if matches!(state, State::WallEntry { .. }) {
            self.reset();
        }
        let origin = self.origin(win_id, side, up, y);
        if dragon {
            let entry = match state {
                State::WallEntry { elapsed } => Some(elapsed / cfg.wall.entry_hold.max(0.001)),
                _ => None,
            };
            let pose = crate::dragon_motion::wall(height, origin, y, up, entry);
            return Some(crate::dragon_motion::window_sprite(pose, side, y, scale));
        }
        let pose = if up {
            if let State::WallEntry { elapsed } = state
                && (height - origin - HALF_HEIGHT).abs() < 8.
                && height > TAIL + HAND
            {
                Pose::base(
                    elapsed / cfg.wall.entry_hold.max(0.001) * BASE_TICKS,
                    true,
                    height,
                )
            } else {
                let run = origin - HAND;
                let t = (1. - y / origin.max(1.)).clamp(0., 1.);
                wall_pose(t * wall_ticks(run, true), run, true, self.sparse)
            }
        } else {
            let t = ((y - origin) / (height - origin).max(1.)).clamp(0., 1.);
            let run = height - TAIL - HAND;
            if run < STEP * 0.5 {
                Pose::rim(t * RIM_TICKS, false)
            } else {
                let span = wall_ticks(run, false);
                let tick = t * (span + BASE_TICKS);
                if tick >= span {
                    Pose::base(tick - span, false, height)
                } else {
                    descend(tick / span, run, self.sparse)
                }
            }
        };
        Some((pose.sprite(side == Side::Left), (pose.y - y) * scale))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::behavior::Dir;
    use crate::manifest::Manifest;
    use std::collections::HashSet;

    fn manifest() -> Manifest {
        toml::from_str(include_str!("../assets/pond_turtle/manifest.toml")).unwrap()
    }

    #[test]
    fn incomplete_and_legacy_packs_never_opt_in() {
        let mut pack = manifest();
        assert!(pack.has_turtle_motion());
        pack.sprites.remove("s-hang-down-7");
        assert!(!pack.has_turtle_motion());
        let pack: Manifest =
            toml::from_str(include_str!("../assets/bearded_dragon/manifest.toml")).unwrap();
        assert!(!pack.has_turtle_motion());
    }

    #[test]
    fn supporting_hands_stay_at_the_same_height_through_each_pull_and_catch() {
        // Independent fingertip measurements from the approved drawings.
        for (i, tick) in [0., 8., 14., 20., 29., 33.].iter().enumerate() {
            for step in 0..2 {
                let p = pull((tick + 38. * step as f64) / 76., 188., false);
                assert_eq!(p.index, i + step * 6);
                let height = p.y + [-107., -107., -107., -97., -54., -19.][i];
                assert_eq!(height, 188. - 94. * step as f64);
                if i >= 3 {
                    assert_eq!(p.y + [0., 0., 0., -191., -148., -113.][i], height - 94.);
                }
            }
        }
        for length in [94., 160., 188., 270.] {
            for (i, tick) in [30., 35., 42.].iter().enumerate() {
                let p = descend(tick / 64., length, false);
                assert_eq!(p.index, 5 + i);
                assert!((p.y + [-96., -113., -107.][i] - length).abs() < 1e-6);
                assert!((p.y + [-2., -19., -13.][i] - length - 94.).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn both_directions_cover_all_frames_at_every_update_rate() {
        let pack = manifest();
        for rate in [10, 15, 30, 60] {
            let mut visited = HashSet::new();
            for up in [true, false] {
                for tick in 0..=rate * 12 {
                    let pose = trunk(814., tick as f64 / (rate * 12) as f64, up, 1. / rate as f64);
                    let sprite = pose.sprite(false);
                    assert!(pack.sprites.contains_key(&sprite.name));
                    assert_eq!(pose.sprite(true).name, sprite.name);
                    for width in [96, 192, 447] {
                        assert!(
                            (pose.grip_x(width, false) + pose.grip_x(width, true) - width as f64)
                                .abs()
                                < 0.001
                        );
                    }
                    visited.insert(sprite.name);
                    let low = trunk(150., tick as f64 / (rate * 12) as f64, up, 1. / rate as f64);
                    assert_eq!(low.part, Part::Rim);
                }
            }
            assert_eq!(visited.len(), 29, "{rate} fps: {visited:?}");
        }
    }

    #[test]
    fn paired_slides_keep_the_long_then_short_brake() {
        for (tick, index) in [
            (42., 7),
            (74., 7),
            (75., 0),
            (117., 7),
            (138., 7),
            (139., 0),
        ] {
            let pose = wall_pose(tick, 564., false, false);
            assert_eq!(pose.index, index, "tick {tick}");
        }
        assert_eq!(wall_ticks(564., false), 75. + 64. + 64.);
    }

    #[test]
    fn window_travel_scales_with_the_art_on_both_sides() {
        for size in [120., 240.] {
            let scale = size / 512.;
            let height = 1240.;
            let host = WinInfo {
                id: 7,
                x: 0.,
                y: 0.,
                w: 800.,
                h: height * scale,
            };
            for side in [Side::Left, Side::Right] {
                for (dragon, speed, half, ticks_up, ticks_down) in [
                    (true, 69.6, 466., 663., 691.),
                    (false, 50.4, HALF_HEIGHT, 322., 311.),
                ] {
                    for up in [true, false] {
                        let mut wall = Wall::default();
                        let mut surface = Surface::WindowWall {
                            win_id: host.id,
                            side,
                            y_local: if up { height - half } else { half } * scale,
                        };
                        let state = if up {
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
                        let seconds = if up { ticks_up } else { ticks_down } / 60.;
                        for rate in [10, 15, 30, 60] {
                            let dt = 1. / rate as f64;
                            let step = wall.travel_dt(&state, &surface, &[host], size, dragon, dt);
                            let distance = (height - half) * scale;
                            assert!(
                                (speed * step * seconds / dt - distance).abs() < 1e-6,
                                "dragon={dragon}, up={up}, ticks={}",
                                distance / (speed * step) * dt * 60.
                            );
                            if let Surface::WindowWall { y_local, .. } = &mut surface {
                                *y_local = height * scale * 0.5;
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn moving_the_host_or_pausing_preserves_the_supporting_hand() {
        let cfg = Config::default();
        for size in [120., 240.] {
            for side in [Side::Left, Side::Right] {
                let mut wall = Wall::default();
                let mut win = WinInfo {
                    id: 7,
                    x: 300.,
                    y: 52.,
                    w: 250.,
                    h: 440.,
                };
                let at = |y: f64| Surface::WindowWall {
                    win_id: 7,
                    side,
                    y_local: y * size / 512.,
                };
                let up = State::ClimbingUp {
                    frame: 0,
                    frame_elapsed: 0.,
                    wall_frames: 0,
                };
                let pause = State::WallPause {
                    elapsed: 0.,
                    duration: 2.,
                    was_climbing_up: true,
                };
                let sample = |wall: &mut Wall, s: &State, win: WinInfo, y: f64| {
                    wall.sample(s, &at(y), &[win], size, &cfg).unwrap()
                };
                sample(&mut wall, &up, win, 295.);
                let held = sample(&mut wall, &up, win, 120.);
                assert_ne!(held.0.name, "s-hang-wall-0");
                assert_eq!(held.0.mirror, side == Side::Left);
                win.y += 133.;
                assert_eq!(sample(&mut wall, &pause, win, 120.), held);
                assert_eq!(sample(&mut wall, &up, win, 120.), held);
                assert!(
                    wall.sample(&State::Grabbed, &Surface::Airborne, &[win], size, &cfg)
                        .is_none()
                );
                assert!(wall.start.is_none());
            }
        }
    }

    #[test]
    fn a_pause_restarts_from_the_folded_pose_and_rest_reaches_sitting() {
        for dir in [Dir::Left, Dir::Right] {
            let mut gait = crate::gait::Gait::default();
            gait.turtle = true;
            gait.ground_step(dir, 0.4, "pond_turtle");
            let mut rest = vec![];
            for _ in 0..110 {
                if let Some(pose) = gait.stop_pose(dir) {
                    if rest.last() != Some(&pose.name) {
                        rest.push(pose.name)
                    }
                }
                gait.settle(1. / 60.);
            }
            assert_eq!(
                rest,
                [
                    "s-brake-1",
                    "s-brake-2",
                    "s-push",
                    "s-lower",
                    "s-pause",
                    "s-ease-1",
                    "s-ease-2",
                    "s-ease-3",
                    "s-ease-4",
                    "s-sit"
                ]
            );
            gait.ground_step(dir, 0.5, "pond_turtle");
            gait.settle(0.42);
            for name in ["s-lower", "s-push", "s-brake-2", "s-brake-1"] {
                gait.ground_step(dir, 0.062, "pond_turtle");
                assert_eq!(gait.posture(dir).unwrap().name, name);
            }
        }
    }
}
