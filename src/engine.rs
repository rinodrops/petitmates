//! Platform-independent game engine helpers.
//!
//! Functions here depend only on `behavior` and `config` types and contain
//! no platform-specific code, so they can be compiled for every target.

use std::collections::HashMap;

use crate::behavior::{State, WALL_PAUSE_FRAMES};
use crate::config::Config;
use crate::manifest::AnimationDef;

/// Advance per-state animation timers and frame counters by `dt` seconds.
/// Returns the current `elapsed` value for `BehaviorContext::elapsed_secs`.
pub fn advance_anim(
    state: &mut State,
    dt: f64,
    cfg: &Config,
    animations: &HashMap<String, AnimationDef>,
) -> f64 {
    match state {
        State::Falling { shocked, .. } => {
            *shocked = (*shocked - dt).max(0.0);
            0.0
        }
        State::Airborne { .. } => 0.0,
        State::Grabbed => 0.0,

        State::LandingStandUp { elapsed }
        | State::Observing { elapsed, .. }
        | State::TurningAround { elapsed, .. }
        | State::SurfaceInteract { elapsed, .. }
        | State::JumpRunup { elapsed, .. }
        | State::WallEntry { elapsed }
        | State::WallPause { elapsed, .. }
        | State::CornerTransitionSide { elapsed, .. }
        | State::CornerTransitionFront { elapsed, .. }
        | State::CornerRest { elapsed, .. } => {
            *elapsed += dt;
            *elapsed
        }

        State::SitIdle { elapsed, head_timer, .. }
        | State::LieIdle { elapsed, head_timer, .. }
        | State::Sleeping { elapsed, head_timer, .. } => {
            *elapsed += dt;
            *head_timer = (*head_timer - dt).max(0.0);
            *elapsed
        }

        State::StandIdle { elapsed, bob_elapsed, bob_phase, bob_next, .. } => {
            *elapsed += dt;
            *bob_elapsed += dt;
            if *bob_elapsed >= *bob_next {
                *bob_elapsed = 0.0;
                *bob_phase = !*bob_phase;
                // Mouth just opened → use open duration; mouth just closed → use long interval.
                *bob_next = if *bob_phase {
                    (cfg.floor.headbob_open_duration[0] + cfg.floor.headbob_open_duration[1]) / 2.0
                } else {
                    (cfg.floor.headbob_period[0] + cfg.floor.headbob_period[1]) / 2.0
                };
            }
            *elapsed
        }

        State::Walking { frame, frame_elapsed, .. } => {
            let anim = animations.get("walk").cloned().unwrap_or_default();
            if anim.distance_driven() { return 0.; }
            *frame_elapsed += dt;
            while *frame_elapsed >= cfg.floor.walk_frame_secs {
                *frame_elapsed -= cfg.floor.walk_frame_secs;
                *frame = (*frame + 1) % anim.cycle_len();
            }
            0.0
        }

        State::Running { frame, frame_elapsed, elapsed, .. } => {
            let anim = animations.get("run")
                .or_else(|| animations.get("walk"))
                .cloned()
                .unwrap_or_default();
            if anim.distance_driven() && !animations.contains_key("run") {
                *elapsed += dt;
                return *elapsed;
            }
            *frame_elapsed += dt;
            while *frame_elapsed >= cfg.floor.run_frame_secs {
                *frame_elapsed -= cfg.floor.run_frame_secs;
                *frame = (*frame + 1) % anim.cycle_len();
            }
            *elapsed += dt;
            *elapsed
        }

        State::ClimbingUp { frame, frame_elapsed, wall_frames }
        | State::ClimbingDown { frame, frame_elapsed, wall_frames } => {
            // Consume the previous pause opportunity even if no new frame
            // is due yet. Never roll again while holding the same drawing.
            *wall_frames %= WALL_PAUSE_FRAMES;
            let anim = animations.get("climb").cloned().unwrap_or_default();
            *frame_elapsed += dt;
            while *frame_elapsed >= cfg.wall.climb_frame_secs {
                *frame_elapsed -= cfg.wall.climb_frame_secs;
                *frame = (*frame + 1) % anim.cycle_len();
                *wall_frames = wall_frames.saturating_add(1);
            }
            0.0
        }

        State::OneShot { animation, frame, frame_elapsed, done, .. } => {

            if *done { return 0.0; }
            let anim = animations.get(animation.as_str()).cloned().unwrap_or_default();
            *frame_elapsed += dt;
            while *frame_elapsed >= anim.frame_secs && !*done {
                *frame_elapsed -= anim.frame_secs;
                *frame += 1;
                if *frame >= anim.frames.max(1) {
                    *done = true;
                }
            }
            0.0
        }
    }
}

/// Returns Y offset in pixels (positive = up) for Walking/Running oscillation.
/// Zero for all other states and for animations without `vertical_oscillation`.
pub fn vertical_offset(state: &State, animations: &HashMap<String, AnimationDef>) -> f64 {
    match state {
        State::Walking { frame, .. } => {
            animations.get("walk")
                .and_then(|a| a.vertical_oscillation.as_ref())
                .map(|osc| ((*frame as f64) * osc.phase_per_frame).sin() * osc.amplitude)
                .unwrap_or(0.0)
        }
        State::Running { frame, .. } => {
            animations.get("run")
                .or_else(|| animations.get("walk"))
                .and_then(|a| a.vertical_oscillation.as_ref())
                .map(|osc| ((*frame as f64) * osc.phase_per_frame).sin() * osc.amplitude)
                .unwrap_or(0.0)
        }
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wall_pause_checks_count_climbing_frames_instead_of_timer_callbacks() {
        let mut cfg = Config::default();
        cfg.wall.climb_frame_secs = 0.17;
        let animations = HashMap::new();
        for fps in [10, 15, 30, 60] {
            for mut state in [
                State::ClimbingUp { frame: 0, frame_elapsed: 0., wall_frames: 0 },
                State::ClimbingDown { frame: 0, frame_elapsed: 0., wall_frames: 0 },
            ] {
                let mut checks = 0;
                for _ in 0..fps * 10 {
                    advance_anim(&mut state, 1. / fps as f64, &cfg, &animations);
                    match state {
                        State::ClimbingUp { wall_frames, .. }
                        | State::ClimbingDown { wall_frames, .. } => {
                            checks += u32::from(wall_frames >= WALL_PAUSE_FRAMES);
                        }
                        _ => unreachable!(),
                    }
                }
                assert_eq!(checks, 19, "{fps} Hz");
            }
        }
    }
}
