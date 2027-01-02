//! Advance only by travel on the current support. Window motion, transfers,
//! drag offsets and gravity do not count toward a stride.
use crate::{
    behavior::{Dir, State, Surface},
    manifest::AnimationDef,
    sprite_map::SpriteRef,
};
use std::collections::HashMap;

#[derive(Default)]
pub struct Gait {
    pub turtle: bool,
    pub dragon: bool,
    extension: f64,
    resume: bool,
    dir: Option<Dir>,
    elapsed: f64,
    distance: f64,
    burst: bool,
    // A brief stop holds the chest up. Prolonged rest belongs to the behavior
    // engine, which continues to advance while the hind legs fold.
    has_stop: bool,
    stopped: Option<f64>,
}

fn local_x(surface: &Surface) -> Option<f64> {
    match surface {
        Surface::Desktop { x } => Some(*x),
        Surface::WindowTop { x_local, .. } | Surface::WindowBottom { x_local, .. } => {
            Some(*x_local)
        }
        _ => None,
    }
}

// Integral of a trapezoidal speed curve, normalized to conserve travel per
// burst. Sampling the integral also handles frames spanning a pause.
fn burst_time(time: f64) -> f64 {
    let period = 1.4;
    let t = time % period;
    let amount = if t < 0.16 {
        t * t / 0.32
    } else if t < 0.7 {
        t - 0.08
    } else if t < 0.86 {
        0.7 - (0.86 - t).powi(2) / 0.32
    } else {
        0.7
    };
    (time / period).floor() * period + 2. * amount
}

const MOVING: f64 = 2.20;
const HOLD: f64 = 2.40;
const PERIOD: f64 = MOVING + HOLD;
const RAMP: f64 = 0.16;
const LOWER: f64 = 10. / 60.;
const RISE: f64 = 9. / 60.;
const BRAKE: [&str; 5] = ["s-brake-1", "s-brake-2", "s-push", "s-lower", "s-pause"];

// Integrate the same acceleration and cruising speed over a longer bout.
// A short final extension ends at the destination, before another pause.
fn bout_phase(time: f64) -> f64 {
    (time - (time / PERIOD).floor() * PERIOD).max(0.)
}

fn dragon_time(time: f64, extension: f64) -> f64 {
    let periods = (time / PERIOD).floor();
    let t = bout_phase(time);
    let end = MOVING + extension;
    let d = if t < RAMP {
        t * t / (2. * RAMP)
    } else if t < end - RAMP {
        t - RAMP * 0.5
    } else {
        end - RAMP - (end - t).max(0.).powi(2) / (2. * RAMP)
    };
    2. * (periods * (MOVING - RAMP) + d)
}

impl Gait {
    pub fn reset(&mut self) {
        *self = Self {
            turtle: self.turtle,
            dragon: self.dragon,
            ..Self::default()
        };
    }

    pub fn step(&mut self, dir: Dir, dt: f64, burst: bool) -> f64 {
        if self.dir != Some(dir) || self.burst != burst || self.stopped.is_some() {
            let resume = self.stopped.is_some() && self.dir == Some(dir);
            self.reset();
            self.resume = resume;
            self.dir = Some(dir);
            self.burst = burst;
        }
        self.has_stop = false;
        let start = self.elapsed;
        self.elapsed += dt;
        if burst && self.dragon {
            dragon_time(self.elapsed, self.extension) - dragon_time(start, self.extension)
        } else if burst {
            burst_time(self.elapsed) - burst_time(start)
        } else {
            dt
        }
    }

    pub fn ground_step(&mut self, dir: Dir, dt: f64, species: &str) -> f64 {
        let travel = self.step(dir, dt, species == "bearded_dragon");
        self.has_stop = matches!(species, "bearded_dragon" | "pond_turtle");
        travel
    }

    pub fn approach(
        &mut self,
        dir: Dir,
        dt: f64,
        species: &str,
        remaining: f64,
        speed: f64,
    ) -> f64 {
        if self.dragon && species == "bearded_dragon" && speed > 0. {
            // Plan before deceleration. Include distance already covered in
            // this bout, so an update spanning a period boundary also works.
            let fresh = self.dir != Some(dir) || self.stopped.is_some() || !self.burst;
            let t = if fresh { 0. } else { bout_phase(self.elapsed) };
            if t <= MOVING - RAMP {
                let extra = remaining / speed + dragon_time(t, 0.) - 2. * (MOVING - RAMP);
                let step = 72. * crate::vivarium::habitat::body_size(species) as f64 / 512.;
                let extension = if extra > 0. && extra * speed <= step && extra * 0.5 < HOLD {
                    extra * 0.5
                } else {
                    0.
                };
                if fresh {
                    self.step(dir, 0., true);
                }
                self.extension = extension;
            } else if t + dt >= PERIOD {
                self.extension = 0.;
            }
        }
        self.ground_step(dir, dt, species)
    }

    // Never replay the lowering pose if a burst has already come to rest.
    fn initial_stop(&self) -> f64 {
        if self.dragon && self.burst {
            // Match the 20 fps lowering frames to the 15 fps full stop.
            // Once the hips are down, start directly on the held pose.
            let pause = bout_phase(self.elapsed) - MOVING - self.extension;
            if pause >= LOWER {
                0.28
            } else {
                pause.max(0.) * 20. / 15.
            }
        } else if self.burst {
            ((self.elapsed % 1.4) - 0.86).clamp(0., 0.12)
        } else {
            0.
        }
    }

    pub fn settle(&mut self, dt: f64) {
        if self.has_stop {
            let t = self.stopped.unwrap_or_else(|| self.initial_stop()) + dt;
            if t < if self.turtle {
                1.82
            } else if self.dragon {
                64. / 60.
            } else {
                0.62
            } {
                self.stopped = Some(t);
                return;
            }
        }
        self.reset();
    }

    pub fn stop_pose(&self, facing: Dir) -> Option<SpriteRef> {
        if !self.has_stop || self.dir != Some(facing) {
            return None;
        }
        let t = self.stopped.unwrap_or_else(|| self.initial_stop());
        Some(SpriteRef {
            name: if self.turtle {
                // Keep the chest up for a brief pause, then lower it into the
                // seated silhouette before returning to the idle behavior.
                match (t * 60.) as u32 {
                    0..=3 => "s-brake-1",
                    4..=7 => "s-brake-2",
                    8..=11 => "s-push",
                    12..=15 => "s-lower",
                    16..=83 => "s-pause",
                    84..=88 => "s-ease-1",
                    89..=93 => "s-ease-2",
                    94..=98 => "s-ease-3",
                    99..=103 => "s-ease-4",
                    _ => "s-sit",
                }
            } else if self.dragon {
                BRAKE[((t * 15.) as usize).min(4)]
            } else if t < 0.12 {
                "s-stand-up"
            } else {
                "s-stand-close"
            }
            .into(),
            mirror: facing == Dir::Right,
        })
    }

    pub fn rest_pose(&self, facing: Dir, lying: bool, elapsed: f64) -> Option<SpriteRef> {
        if self.dragon {
            let time = self.stopped.filter(|_| self.dir == Some(facing));
            let name = if let Some(t) = time.filter(|t| *t >= 0.65) {
                if !lying {
                    return None;
                }
                if t < 56. / 60. { "s-sit" } else { "s-settle" }
            } else if !self.has_stop && lying {
                match ((elapsed % 3.6) * 5.) as usize {
                    5 | 11 => "s-relax-1",
                    6 | 10 => "s-relax-2",
                    7..=9 => "s-relax-3",
                    _ => return None,
                }
            } else {
                return self.stop_pose(facing);
            };
            return Some(SpriteRef {
                name: name.into(),
                mirror: facing == Dir::Right,
            });
        }
        self.stop_pose(facing)
    }

    pub fn travel(&mut self, distance: f64, size: f64) {
        if size > 0. {
            self.distance += distance.abs() * 512. / size;
        }
    }

    pub fn tick(&self, walk: &AnimationDef) -> usize {
        let periods = self.distance / walk.stride_px;
        if self.dragon && self.burst && walk.frames == 12 {
            return ((periods * 12.).round() as usize + 6) % 12;
        }
        (periods.fract() * walk.cycle_len() as f64 + 1e-8).floor() as usize
            % walk.cycle_len() as usize
    }

    pub fn posture(&self, dir: Dir) -> Option<SpriteRef> {
        if self.dir != Some(dir) || self.stopped.is_some() {
            return None;
        }
        let t = self.elapsed % 1.4;
        let name = if self.turtle && self.has_stop {
            if self.resume {
                ["s-lower", "s-push", "s-brake-2", "s-brake-1"]
                    .get((self.elapsed * 15.) as usize)
                    .copied()?
            } else if self.elapsed <= 0.105 {
                "s-push"
            } else {
                return None;
            }
        } else if self.burst && self.dragon {
            let pause = bout_phase(self.elapsed) - MOVING - self.extension;
            if pause < 0. {
                return None;
            }
            let remaining = PERIOD - bout_phase(self.elapsed);
            if pause < LOWER {
                BRAKE[(pause * 20.) as usize]
            } else if remaining < RISE {
                BRAKE[((remaining * 30.) as usize).min(3)]
            } else {
                "s-pause"
            }
        } else if self.burst {
            if t < 0.06 || (0.86..0.98).contains(&t) || t >= 1.32 {
                "s-stand-up"
            } else if t >= 0.98 {
                "s-stand-close"
            } else {
                return None;
            }
        } else if self.has_stop && self.elapsed <= 0.105 {
            "s-stand-up"
        } else {
            return None;
        };
        Some(SpriteRef {
            name: name.into(),
            mirror: dir == Dir::Right,
        })
    }

    pub fn desktop_step(
        &mut self,
        state: &State,
        surface: &Surface,
        animations: &HashMap<String, AnimationDef>,
        species: &str,
        dt: f64,
    ) -> (f64, Option<f64>) {
        if let State::Walking { dir, .. } | State::Running { dir, .. } = state
            && let Some(x) = local_x(surface)
            && animations
                .get("walk")
                .is_some_and(AnimationDef::distance_driven)
            && !(matches!(state, State::Running { .. }) && animations.contains_key("run"))
        {
            let travel = if matches!(state, State::Walking { .. })
                && matches!(surface, Surface::WindowTop { .. } | Surface::Desktop { .. })
            {
                self.ground_step(*dir, dt, species)
            } else {
                self.step(*dir, dt, false)
            };
            return (travel, Some(x));
        }
        if Self::can_stop(state, surface) {
            self.settle(dt);
        } else {
            self.reset();
        }
        (dt, None)
    }

    fn can_stop(state: &State, surface: &Surface) -> bool {
        matches!(surface, Surface::Desktop { .. } | Surface::WindowTop { .. })
            && matches!(
                state,
                State::Observing { .. }
                    | State::StandIdle { .. }
                    | State::SitIdle {
                        head_front: false,
                        ..
                    }
                    | State::LieIdle {
                        head_front: false,
                        ..
                    }
            )
    }

    pub fn desktop_stop(&self, state: &State, surface: &Surface, facing: Dir) -> Option<SpriteRef> {
        // State transitions can occur after physics and before this draw.
        if Self::can_stop(state, surface) {
            if let State::LieIdle { elapsed, .. } = state {
                return self.rest_pose(facing, true, *elapsed);
            }
            return self.rest_pose(facing, false, 0.);
        }
        None
    }

    pub fn desktop_pose(
        &mut self,
        state: &mut State,
        surface: &Surface,
        start: Option<f64>,
        size: f64,
        animations: &HashMap<String, AnimationDef>,
    ) {
        if let (Some(x), Some(end), Some(walk)) = (start, local_x(surface), animations.get("walk"))
            && let State::Walking { frame, .. } | State::Running { frame, .. } = state
        {
            self.travel(end - x, size);
            *frame = self.tick(walk) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::AnimMode;

    #[test]
    fn stops_lower_the_hindquarters_before_a_full_rest() {
        let animations = HashMap::from([(
            "walk".into(),
            AnimationDef {
                frames: 8,
                mode: AnimMode::Loop,
                stride_px: 108.,
                ..Default::default()
            },
        )]);
        for species in ["bearded_dragon", "pond_turtle"] {
            for fps in [10, 15, 30, 60] {
                for dir in [Dir::Left, Dir::Right] {
                    let mut gait = Gait::default();
                    let dt = 1. / fps as f64;
                    let floor = Surface::Desktop { x: 100. };
                    let walk = State::Walking {
                        dir,
                        frame: 0,
                        frame_elapsed: 0.,
                    };
                    let rest = State::LieIdle {
                        elapsed: 0.,
                        duration: 2.,
                        head_front: false,
                        head_timer: 1.,
                    };
                    gait.desktop_step(&walk, &floor, &animations, species, 0.45);
                    assert!(gait.posture(dir).is_none());
                    assert_eq!(
                        gait.desktop_stop(&rest, &floor, dir).unwrap().name,
                        "s-stand-up"
                    );
                    assert!(gait.desktop_stop(&rest, &Surface::Airborne, dir).is_none());
                    assert!(gait.desktop_stop(&State::Grabbed, &floor, dir).is_none());
                    let mut seen = false;
                    for _ in 0..fps {
                        gait.desktop_step(&rest, &floor, &animations, species, dt);
                        if let Some(pose) = gait.desktop_stop(&rest, &floor, dir) {
                            assert_eq!(pose.mirror, dir == Dir::Right);
                            seen |= pose.name == "s-stand-close";
                        }
                    }
                    assert!(seen);
                    assert!(gait.desktop_stop(&rest, &floor, dir).is_none());
                    gait.desktop_step(&walk, &floor, &animations, species, 0.04);
                    assert_eq!(gait.posture(dir).unwrap().name, "s-stand-up");
                    assert!(gait.posture(dir.opposite()).is_none());
                }
            }
        }
    }

    #[test]
    fn burst_pause_prepares_to_launch_without_starting_another_stride() {
        let mut gait = Gait::default();
        let dir = Dir::Left;
        gait.ground_step(dir, 0.86, "bearded_dragon");
        for (dt, name) in [
            (0.05, "s-stand-up"),
            (0.18, "s-stand-close"),
            (0.25, "s-stand-up"),
        ] {
            assert_eq!(gait.ground_step(dir, dt, "bearded_dragon"), 0.);
            assert_eq!(gait.posture(dir).unwrap().name, name);
        }
        gait.reset();
        gait.ground_step(dir, 1.12, "bearded_dragon");
        gait.settle(0.01);
        assert_eq!(gait.stop_pose(dir).unwrap().name, "s-stand-close");
        gait.ground_step(dir, 0.1, "leopard_gecko");
        assert!(gait.posture(dir).is_none());
        gait.settle(0.01);
        assert!(gait.stop_pose(dir).is_none());
    }

    #[test]
    fn same_travel_at_all_rates_and_both_scales() {
        for fps in [10, 15, 30, 60] {
            for size in [120., 240.] {
                for dir in [Dir::Left, Dir::Right] {
                    let mut a = Gait::default();
                    let walk = AnimationDef {
                        frames: 20,
                        mode: AnimMode::Loop,
                        stride_px: 128.,
                        ..Default::default()
                    };
                    for _ in 0..fps * 7 {
                        let dt = a.step(dir, 1. / fps as f64, true);
                        a.travel(dt * size / 8., size);
                    }
                    assert!((a.distance - 448.).abs() < 1e-6);
                    assert_eq!(a.tick(&walk), 10);
                    a.step(dir.opposite(), 0., true);
                    assert_eq!(a.tick(&walk), 0);
                }
            }
        }
    }

    #[test]
    fn moving_a_window_or_losing_support_cannot_add_steps() {
        let mut a = Gait::default();
        let anims = HashMap::from([(
            "walk".into(),
            AnimationDef {
                stride_px: 128.,
                ..Default::default()
            },
        )]);
        let mut state = State::Walking {
            dir: Dir::Left,
            frame: 0,
            frame_elapsed: 0.,
        };
        let local = Surface::WindowTop {
            win_id: 123,
            x_local: 35.,
        };
        let (_, start) = a.desktop_step(&state, &local, &anims, "pond_turtle", 0.1);
        a.desktop_pose(&mut state, &local, start, 128., &anims);
        assert_eq!(a.distance, 0.);
        a.desktop_pose(
            &mut state,
            &Surface::WindowTop {
                win_id: 123,
                x_local: 26.,
            },
            start,
            128.,
            &anims,
        );
        assert_eq!(a.tick(&anims["walk"]), 1);
        a.desktop_step(&state, &Surface::Airborne, &anims, "pond_turtle", 0.1);
        assert_eq!(a.distance, 0.);
    }
}
