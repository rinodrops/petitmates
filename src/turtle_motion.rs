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

    fn base(t: f64, height: f64) -> Self {
        let i = ((t * 5.) as usize).min(4);
        Self {
            part: Part::Base,
            index: i,
            y: height - TAIL + BASE[i],
        }
    }
    fn rim(t: f64) -> Self {
        let i = ((t * 4.) as usize).min(3);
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
fn pull(t: f64, run: f64) -> Pose {
    let steps = (run / STEP).round().max(0.) as usize;
    let phase = t.clamp(0., 1.) * steps as f64;
    let remaining = steps.saturating_sub(phase.floor() as usize);
    let i = frame(phase.fract() * 38., &[8., 14., 20., 29., 33., 38.]);
    Pose {
        part: Part::Up,
        index: 6 * (remaining % 2) + i,
        y: HAND + remaining as f64 * STEP - UP[i],
    }
}

fn descend(t: f64, run: f64) -> Pose {
    let count = (run / 188.).round().max(1.) as usize;
    let phase = t.clamp(0., 1.) * count as f64;
    let n = (phase.floor() as usize).min(count - 1);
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
    let tick = (phase - n as f64) * if short { 75. } else { 64. };
    let i = frame(tick, &[11., 18., 22., 26., 30., 35., 42., 75.]);
    // The first two and final three drawings have locked hands. Absorb
    // distance differences only while the claws slide along the support.
    let slip = [0., 0., 0.075, 0.36, 0.74, 1., 1., 1.][i];
    let drift = match i {
        2 => (tick - 20.) * 1.5,
        3 => (tick - 24.) * 4.75,
        4 => (tick - 28.) * 6.,
        _ => 0.,
    };
    let y = start + DOWN[i] + (length - 160.) * slip + drift * (length / 160.);
    Pose {
        part: Part::Down,
        index: i,
        y: HAND + y,
    }
}

pub fn trunk(height: f64, t: f64, up: bool) -> Pose {
    let t = t.clamp(0., 1.);
    let run = (height - TAIL - HAND).max(0.);
    if run < STEP * 0.5 {
        // On a low ledge there is no space for a full pull. Keep the
        // leading feet at the lip and skip the long hanging poses.
        return Pose::rim(if up { t } else { 1. - t });
    }
    let edge = (0.5 / (1. + run / 240.)).clamp(0.04, 0.27);
    let u = if up { t } else { 1. - t };
    if u < edge {
        return Pose::base(u / edge, height);
    }
    if u >= 1. - edge {
        return Pose::rim((u - 1. + edge) / edge);
    }
    let p = (t - edge) / (1. - 2. * edge);
    if up { pull(p, run) } else { descend(p, run) }
}

/// The same window-local start survives WallPause. Moving the host window
/// cannot add distance or change the frame. Discard it on a transfer.
#[derive(Default)]
pub struct Wall {
    start: Option<(u32, Side, bool, f64)>,
}

impl Wall {
    pub fn reset(&mut self) {
        self.start = None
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
            return Some((Pose::rim(t).sprite(*side == Side::Left), 0.));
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
        let origin = match self.start {
            Some((id, s, r, from))
                if id == win_id
                    && s == side
                    && r == up
                    && !matches!(state, State::WallEntry { .. }) =>
            {
                from
            }
            _ => {
                self.start = Some((win_id, side, up, y));
                y
            }
        };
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
                Pose::base(elapsed / cfg.wall.entry_hold.max(0.001), height)
            } else {
                pull(1. - y / origin.max(1.), origin - HAND)
            }
        } else {
            let t = ((y - origin) / (height - origin).max(1.)).clamp(0., 1.);
            let run = height - TAIL - HAND;
            if run < STEP * 0.5 {
                Pose::rim(1. - t)
            } else {
                let edge = (115. / (height - origin).max(1.)).min(0.30);
                if t >= 1. - edge {
                    Pose::base((1. - t) / edge, height)
                } else {
                    descend(t / (1. - edge), run)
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
                let p = pull((tick + 38. * step as f64) / 76., 188.);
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
                let p = descend(tick / 64., length);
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
                    let pose = trunk(814., tick as f64 / (rate * 12) as f64, up);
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
                    let low = trunk(150., tick as f64 / (rate * 12) as f64, up);
                    assert_eq!(low.part, Part::Rim);
                }
            }
            assert_eq!(visited.len(), 29, "{rate} fps: {visited:?}");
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
