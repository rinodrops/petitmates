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
    dir: Option<Dir>,
    elapsed: f64,
    distance: f64,
    burst: bool,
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

impl Gait {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn step(&mut self, dir: Dir, dt: f64, burst: bool) -> f64 {
        if self.dir != Some(dir) || self.burst != burst {
            self.reset();
            self.dir = Some(dir);
            self.burst = burst;
        }
        let start = self.elapsed;
        self.elapsed += dt;
        if burst {
            burst_time(self.elapsed) - burst_time(start)
        } else {
            dt
        }
    }

    pub fn travel(&mut self, distance: f64, size: f64) {
        if size > 0. {
            self.distance += distance.abs() * 512. / size;
        }
    }

    pub fn tick(&self, walk: &AnimationDef) -> usize {
        let periods = self.distance / walk.stride_px;
        (periods.fract() * walk.cycle_len() as f64 + 1e-8).floor() as usize
            % walk.cycle_len() as usize
    }

    pub fn posture(&self, dir: Dir) -> Option<SpriteRef> {
        if !self.burst || self.dir != Some(dir) {
            return None;
        }
        let t = self.elapsed % 1.4;
        let name = if t < 0.06 || (0.86..0.98).contains(&t) {
            "s-stand-up"
        } else if t >= 0.98 {
            "s-stand-close"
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
            let burst = species == "bearded_dragon" && matches!(state, State::Walking { .. });
            return (self.step(*dir, dt, burst), Some(x));
        }
        self.reset();
        (dt, None)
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
