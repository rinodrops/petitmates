//! Built-in Phase-1 behavior driver.
//!
//! All timing thresholds come from `Config` (hot-reloadable TOML).
//! Frame advancement and physics are handled by the engine (`macos.rs`);
//! this module only decides *which state to enter next*.

use std::sync::Mutex;
use std::time::Instant;

use rand::rngs::SmallRng;
use rand::{Rng, SeedableRng};

use crate::behavior::{
    BehaviorContext, BehaviorScript, Dir, LandingMode, Side, State, Surface, Transition, WALL_PAUSE_FRAMES,
};

// ---- Helpers ----

fn dir_to_side(dir: Dir) -> Side {
    match dir {
        Dir::Left => Side::Left,
        Dir::Right => Side::Right,
    }
}

// ---- TerrestrialBehavior ----

pub struct TerrestrialBehavior {
    rng: Mutex<SmallRng>,
    /// Instant of the last window-to-window jump (or app start).
    last_outing: Mutex<Instant>,
    /// Next forced-outing deadline in seconds (randomised on each jump).
    next_outing_secs: Mutex<f64>,
    /// Instant when the last running burst ended (or app start).
    last_run_end: Mutex<Instant>,
    /// Seconds until the next spontaneous running burst.
    next_run_secs: Mutex<f64>,
}

impl TerrestrialBehavior {
    pub fn new() -> Self {
        Self {
            rng: Mutex::new(SmallRng::from_os_rng()),
            last_outing: Mutex::new(Instant::now()),
            next_outing_secs: Mutex::new(f64::MAX), // filled on first config read
            last_run_end: Mutex::new(Instant::now()),
            next_run_secs: Mutex::new(f64::MAX),    // filled on first Walking tick
        }
    }

    /// Returns true if the forced-outing cooldown has elapsed.
    fn outing_due(&self, cfg: &crate::config::Config) -> bool {
        let interval = cfg.corner.outing_interval;
        // Disabled when both bounds are 0.
        if interval[0] <= 0.0 && interval[1] <= 0.0 {
            return false;
        }
        let deadline = *self.next_outing_secs.lock().unwrap();
        // Initialise deadline on first call (deadline == MAX means not set yet).
        if deadline == f64::MAX {
            let secs = self.rnd_range(interval);
            *self.next_outing_secs.lock().unwrap() = secs;
            return false;
        }
        self.last_outing.lock().unwrap().elapsed().as_secs_f64() >= deadline
    }

    /// Record that a window-to-window jump just happened and reset the timer.
    fn record_outing(&self, cfg: &crate::config::Config) {
        *self.last_outing.lock().unwrap() = Instant::now();
        let secs = self.rnd_range(cfg.corner.outing_interval);
        *self.next_outing_secs.lock().unwrap() = secs;
    }

    fn rnd(&self) -> f64 {
        self.rng.lock().unwrap().random::<f64>()
    }

    fn rnd_range(&self, range: [f64; 2]) -> f64 {
        range[0] + self.rnd() * (range[1] - range[0])
    }

    fn rnd_bool(&self, prob: f64) -> bool {
        self.rnd() < prob
    }

    /// Returns true when the run cooldown has elapsed; initialises on first call.
    fn run_due(&self, cfg: &crate::config::Config) -> bool {
        let interval = cfg.floor.run_interval;
        let deadline = *self.next_run_secs.lock().unwrap();
        if deadline == f64::MAX {
            *self.next_run_secs.lock().unwrap() = self.rnd_range(interval);
            return false;
        }
        self.last_run_end.lock().unwrap().elapsed().as_secs_f64() >= deadline
    }

    fn record_run_end(&self, cfg: &crate::config::Config) {
        *self.last_run_end.lock().unwrap() = Instant::now();
        *self.next_run_secs.lock().unwrap() = self.rnd_range(cfg.floor.run_interval);
    }

    /// Direction toward the nearer corner (used when choosing where to walk).
    fn toward_corner(surface_progress: f64) -> Dir {
        if surface_progress < 0.5 { Dir::Left } else { Dir::Right }
    }

    fn make_stand_idle(&self, ctx: &BehaviorContext) -> State {
        let dur = self.rnd_range(ctx.config.floor.stand_duration);
        let bob_next = self.rnd_range(ctx.config.floor.headbob_period);
        State::StandIdle { elapsed: 0.0, duration: dur, bob_elapsed: 0.0, bob_phase: false, bob_next }
    }

    fn make_sit_idle(&self, ctx: &BehaviorContext) -> State {
        let dur   = self.rnd_range(ctx.config.floor.sit_duration);
        let timer = self.rnd_range(ctx.config.floor.head_side_duration);
        State::SitIdle { elapsed: 0.0, duration: dur, head_front: false, head_timer: timer }
    }

    fn make_lie_idle(&self, ctx: &BehaviorContext) -> State {
        let dur   = self.rnd_range(ctx.config.floor.lie_duration);
        let timer = self.rnd_range(ctx.config.floor.head_side_duration);
        State::LieIdle { elapsed: 0.0, duration: dur, head_front: false, head_timer: timer }
    }

    fn make_sleeping(&self, ctx: &BehaviorContext) -> State {
        let dur   = self.rnd_range(ctx.config.floor.sleep_duration);
        let timer = self.rnd_range(ctx.config.floor.head_side_duration);
        State::Sleeping { elapsed: 0.0, duration: dur, head_front: false, head_timer: timer }
    }

    /// Advance the head-turn timer. Returns a `Transition::To` with the same
    /// state type but updated `head_front`/`head_timer` if the timer has fired,
    /// or `None` if the character should keep looking the same way.
    fn tick_head_sit(&self, elapsed: f64, duration: f64, head_front: bool, head_timer: f64, cfg: &crate::config::Config) -> Option<State> {
        if head_timer > 0.0 { return None; }
        let (new_front, new_timer) = if head_front {
            (false, self.rnd_range(cfg.floor.head_side_duration))
        } else {
            (true, self.rnd_range(cfg.floor.head_front_duration))
        };
        Some(State::SitIdle { elapsed, duration, head_front: new_front, head_timer: new_timer })
    }

    fn tick_head_lie(&self, elapsed: f64, duration: f64, head_front: bool, head_timer: f64, cfg: &crate::config::Config) -> Option<State> {
        if head_timer > 0.0 { return None; }
        let (new_front, new_timer) = if head_front {
            (false, self.rnd_range(cfg.floor.head_side_duration))
        } else {
            (true, self.rnd_range(cfg.floor.head_front_duration))
        };
        Some(State::LieIdle { elapsed, duration, head_front: new_front, head_timer: new_timer })
    }

    fn tick_head_sleep(&self, elapsed: f64, duration: f64, head_front: bool, head_timer: f64, cfg: &crate::config::Config) -> Option<State> {
        if head_timer > 0.0 { return None; }
        let (new_front, new_timer) = if head_front {
            (false, self.rnd_range(cfg.floor.head_side_duration))
        } else {
            (true, self.rnd_range(cfg.floor.head_front_duration))
        };
        Some(State::Sleeping { elapsed, duration, head_front: new_front, head_timer: new_timer })
    }

    fn walk_to_corner(&self, ctx: &BehaviorContext) -> State {
        let dir = Self::toward_corner(ctx.surface_progress);
        State::Walking { dir, frame: 0, frame_elapsed: 0.0 }
    }
}

impl BehaviorScript for TerrestrialBehavior {
    fn outing_info(&self, cfg: &crate::config::Config) -> Option<(f64, f64)> {
        let interval = cfg.corner.outing_interval;
        if interval[0] <= 0.0 && interval[1] <= 0.0 {
            return None;
        }
        let total = *self.next_outing_secs.lock().unwrap();
        if total == f64::MAX {
            return None; // not yet initialised
        }
        let elapsed = self.last_outing.lock().unwrap().elapsed().as_secs_f64();
        let remaining = (total - elapsed).max(0.0);
        Some((remaining, total))
    }

    fn next_state(&self, ctx: &BehaviorContext) -> Transition {
        let cfg = ctx.config;
        let e = ctx.elapsed_secs;

        match ctx.state {
            // ── Falling / Airborne ───────────────────────────────────
            // Physics (vx/vy, position) is updated by the engine.
            // Transition to a new state is triggered by on_landed() / arrival detection.
            State::Falling { .. } | State::Airborne { .. } => Transition::Stay,

            // ── Landing ──────────────────────────────────────────────
            State::LandingStandUp { .. } => {
                if e >= cfg.floor.standup_duration {
                    let dur = self.rnd_range(cfg.floor.observe_duration);
                    Transition::To(State::Observing { elapsed: 0.0, duration: dur })
                } else {
                    Transition::Stay
                }
            }

            // ── Observation phase ─────────────────────────────────────
            State::Observing { duration, .. } => {
                if e < *duration { return Transition::Stay; }
                // Spontaneous window attraction: jump toward a nearby window before
                // defaulting to the usual corner-walk / peek cycle.
                if let Surface::Desktop { .. } = ctx.surface {
                    if let Some((_, side, _)) = ctx.attract_target {
                        if self.rnd_bool(cfg.jump.climb_attract_prob) {
                            let dir = match side {
                                Side::Right => Dir::Left,
                                Side::Left  => Dir::Right,
                            };
                            return Transition::To(State::Walking { dir, frame: 0, frame_elapsed: 0.0 });
                        }
                    }
                }
                let dir = Self::toward_corner(ctx.surface_progress);
                if self.rnd_bool(cfg.floor.peek_prob) {
                    Transition::To(State::SurfaceInteract {
                        animation: "peek-down".to_string(),
                        elapsed: 0.0,
                        duration: cfg.floor.peek_duration,
                        dir,
                    })
                } else {
                    Transition::To(State::Walking { dir, frame: 0, frame_elapsed: 0.0 })
                }
            }

            // ── SurfaceInteract ───────────────────────────────────────
            State::SurfaceInteract { dir, duration, .. } => {
                if e < *duration { return Transition::Stay; }
                if self.rnd_bool(cfg.floor.peek_walk_prob) {
                    Transition::To(State::Walking { dir: *dir, frame: 0, frame_elapsed: 0.0 })
                } else {
                    Transition::To(State::TurningAround { elapsed: 0.0, to_dir: dir.opposite() })
                }
            }

            // ── Walking ───────────────────────────────────────────────
            // Frame advancement is handled by the engine.
            // Here we only react to reaching an edge.
            State::Walking { dir, .. } => {
                // On the desktop, trigger a wall jump as soon as a target window
                // comes within wall_jump_max_dist — but only if NOT at the screen
                // edge (at_edge=true means we are at the screen boundary; jumping
                // toward an off-screen or edge-hugging window would send the
                // character off-screen).
                if matches!(ctx.surface, Surface::Desktop { .. }) && !ctx.at_edge {
                    if let Some((win_id, side)) = &ctx.jump_target {
                        return Transition::To(State::JumpRunup {
                            elapsed: 0.0,
                            target_win_id: *win_id,
                            target_side: *side,
                            landing_mode: LandingMode::ClimbFromBottom,
                        });
                    }
                }
                if !ctx.at_edge {
                    // Spontaneous run burst.
                    if self.run_due(cfg) {
                        let duration = self.rnd_range(cfg.floor.run_duration);
                        return Transition::To(State::Running {
                            dir: *dir, frame: 0, frame_elapsed: 0.0,
                            elapsed: 0.0, duration,
                        });
                    }
                    // WindowUpperCorner always reports at_edge=false, so a
                    // character that arrives here in Walking state would loop
                    // forever on Transition::Stay.  Re-issue the transition so
                    // the platform code can snap the surface to WindowTop.
                    if let Surface::WindowUpperCorner { side, .. } = ctx.surface {
                        let inward = match side {
                            Side::Left  => Dir::Right,
                            Side::Right => Dir::Left,
                        };
                        return Transition::To(State::Walking {
                            dir: inward, frame: 0, frame_elapsed: 0.0,
                        });
                    }
                    return Transition::Stay;
                }
                match ctx.surface {
                    Surface::WindowTop { .. } => {
                        // idle rate (90% → idle 90% of the time, period).
                        if self.rnd_bool(cfg.floor.edge_idle_prob) {
                            let r = self.rnd();
                            if r < cfg.floor.edge_arrive_stand_prob {
                                return Transition::To(self.make_stand_idle(ctx));
                            } else if r < cfg.floor.edge_arrive_sit_prob {
                                return Transition::To(self.make_sit_idle(ctx));
                            } else if r < cfg.floor.edge_arrive_lie_prob {
                                return Transition::To(self.make_lie_idle(ctx));
                            } else {
                                return Transition::To(self.make_sleeping(ctx));
                            }
                        }
                        // Among the (1 - edge_idle_prob) fraction: small chance of
                        // surprised fall, otherwise round the corner.
                        if self.rnd_bool(cfg.floor.edge_fall_prob) {
                            return Transition::To(State::Falling {
                                vx: 0.0, vy: 0.0,
                                shocked: cfg.floor.shocked_duration,
                            });
                        }
                        Transition::To(State::CornerTransitionSide {
                            elapsed: 0.0,
                            going_up: false,
                            side: dir_to_side(*dir),
                        })
                    }
                    Surface::Desktop { .. } => {
                        if let Some((win_id, side)) = &ctx.jump_target {
                            Transition::To(State::JumpRunup {
                                elapsed: 0.0,
                                target_win_id: *win_id,
                                target_side: *side,
                                landing_mode: LandingMode::ClimbFromBottom,
                            })
                        } else {
                            // No reachable window at screen boundary: idle briefly,
                            // then walk inward on the next evaluation.  This breaks
                            // the infinite edge-bounce loop that occurs when
                            // attract_target points to a window that is too far or
                            // has since moved beyond the screen edge.
                            Transition::To(self.make_stand_idle(ctx))
                        }
                    }
                    Surface::WindowBottom { .. } => {
                        Transition::To(State::TurningAround { elapsed: 0.0, to_dir: dir.opposite() })
                    }
                    Surface::WindowUpperCorner { side, .. } => {
                        // Same recovery as in the !at_edge branch above.
                        let inward = match side {
                            Side::Left  => Dir::Right,
                            Side::Right => Dir::Left,
                        };
                        Transition::To(State::Walking { dir: inward, frame: 0, frame_elapsed: 0.0 })
                    }
                    _ => Transition::Stay,
                }
            }

            // ── Running ───────────────────────────────────────────────
            State::Running { dir, duration, .. } => {
                // Duration elapsed or edge reached → return to Walking.
                if e >= *duration || ctx.at_edge {
                    self.record_run_end(cfg);
                    return Transition::To(State::Walking { dir: *dir, frame: 0, frame_elapsed: 0.0 });
                }
                // Same jump-target check as Walking.
                if matches!(ctx.surface, Surface::Desktop { .. }) {
                    if let Some((win_id, side)) = &ctx.jump_target {
                        self.record_run_end(cfg);
                        return Transition::To(State::JumpRunup {
                            elapsed: 0.0,
                            target_win_id: *win_id,
                            target_side: *side,
                            landing_mode: LandingMode::ClimbFromBottom,
                        });
                    }
                }
                Transition::Stay
            }

            // ── TurningAround ─────────────────────────────────────────
            State::TurningAround { to_dir, .. } => {
                if e < cfg.floor.turn_duration { return Transition::Stay; }
                if self.rnd_bool(cfg.floor.turn_walk_prob) {
                    Transition::To(State::Walking { dir: *to_dir, frame: 0, frame_elapsed: 0.0 })
                } else {
                    Transition::To(self.make_stand_idle(ctx))
                }
            }

            // ── StandIdle ─────────────────────────────────────────────
            // Head-bob advancement (bob_elapsed / bob_phase) is done by the engine.
            State::StandIdle { duration, .. } => {
                if e < *duration { return Transition::Stay; }
                // Forced outing: jump to a nearby window if the cooldown has elapsed.
                if !matches!(ctx.surface, Surface::Desktop { .. }) && self.outing_due(cfg) {
                    if let Some((win_id, side, landing_mode)) = ctx.attract_target {
                        self.record_outing(cfg);
                        return Transition::To(State::JumpRunup {
                            elapsed: 0.0,
                            target_win_id: win_id,
                            target_side: side,
                            landing_mode,
                        });
                    } else {
                        // No window in range; reset timer to retry after the next interval.
                        self.record_outing(cfg);
                    }
                }
                // At a window-top edge: either deepen the idle chain or round the corner.
                if ctx.at_edge {
                    if let Surface::WindowTop { .. } = ctx.surface {
                        return if self.rnd_bool(cfg.floor.edge_stand_to_sit_prob) {
                            Transition::To(self.make_sit_idle(ctx))
                        } else {
                            // Use surface_progress (position) rather than facing to determine
                            // which corner to approach.  After TurningAround, facing can point
                            // inward while the character is still at the opposite edge, which
                            // would send it to the wrong corner.
                            let side = if ctx.surface_progress < 0.5 { Side::Left } else { Side::Right };
                            Transition::To(State::CornerTransitionSide {
                                elapsed: 0.0,
                                going_up: false,
                                side,
                            })
                        };
                    }
                    // Desktop / WindowBottom edge: walk inward.  Skip the attract_target
                    // check below to avoid re-triggering toward the same unreachable window.
                    if matches!(ctx.surface, Surface::Desktop { .. } | Surface::WindowBottom { .. }) {
                        let dir = if ctx.surface_progress < 0.5 { Dir::Right } else { Dir::Left };
                        return Transition::To(State::Walking { dir, frame: 0, frame_elapsed: 0.0 });
                    }
                }
                // Spontaneous window attraction (Desktop only).
                if let Surface::Desktop { .. } = ctx.surface {
                    if let Some((win_id, side, _)) = ctx.attract_target {
                        if self.rnd_bool(cfg.jump.climb_attract_prob) {
                            let dir = match side {
                                Side::Right => Dir::Left,
                                Side::Left  => Dir::Right,
                            };
                            let _ = win_id;
                            return Transition::To(State::Walking { dir, frame: 0, frame_elapsed: 0.0 });
                        }
                    }
                }
                let r = self.rnd();
                if r < cfg.floor.stand_idle_sit_prob {
                    Transition::To(self.make_sit_idle(ctx))
                } else if r < cfg.floor.stand_idle_walk_prob {
                    Transition::To(self.walk_to_corner(ctx))
                } else if r < cfg.floor.stand_idle_turn_prob {
                    Transition::To(State::TurningAround {
                        elapsed: 0.0,
                        to_dir: ctx.facing.opposite(),
                    })
                } else {
                    Transition::To(State::SurfaceInteract {
                        animation: "peek-down".to_string(),
                        elapsed: 0.0,
                        duration: cfg.floor.peek_duration,
                        dir: ctx.facing,
                    })
                }
            }

            // ── SitIdle ──────────────────────────────────────────────
            State::SitIdle { duration, head_front, head_timer, .. } => {
                // Head-turn tick (timer decremented by engine via elapsed).
                if let Some(s) = self.tick_head_sit(e, *duration, *head_front, *head_timer, cfg) {
                    return Transition::To(s);
                }
                if e < *duration { return Transition::Stay; }
                // Forced outing.
                if !matches!(ctx.surface, Surface::Desktop { .. }) && self.outing_due(cfg) {
                    if let Some((win_id, side, landing_mode)) = ctx.attract_target {
                        self.record_outing(cfg);
                        return Transition::To(State::JumpRunup {
                            elapsed: 0.0,
                            target_win_id: win_id,
                            target_side: side,
                            landing_mode,
                        });
                    } else {
                        self.record_outing(cfg);
                    }
                }
                // At a window-top edge: deeper idle (lie) or back to stand.
                if ctx.at_edge {
                    if let Surface::WindowTop { .. } = ctx.surface {
                        return if self.rnd_bool(cfg.floor.edge_sit_to_lie_prob) {
                            Transition::To(self.make_lie_idle(ctx))
                        } else {
                            Transition::To(self.make_stand_idle(ctx))
                        };
                    }
                    // Desktop / WindowBottom edge: walk inward.
                    if matches!(ctx.surface, Surface::Desktop { .. } | Surface::WindowBottom { .. }) {
                        let dir = if ctx.surface_progress < 0.5 { Dir::Right } else { Dir::Left };
                        return Transition::To(State::Walking { dir, frame: 0, frame_elapsed: 0.0 });
                    }
                }
                // Spontaneous window attraction (Desktop only).
                if let Surface::Desktop { .. } = ctx.surface {
                    if let Some((win_id, side, _)) = ctx.attract_target {
                        if self.rnd_bool(cfg.jump.climb_attract_prob) {
                            let dir = match side {
                                Side::Right => Dir::Left,
                                Side::Left  => Dir::Right,
                            };
                            let _ = win_id;
                            return Transition::To(State::Walking { dir, frame: 0, frame_elapsed: 0.0 });
                        }
                    }
                }
                let r = self.rnd();
                if r < cfg.floor.sit_idle_lie_prob {
                    Transition::To(self.make_lie_idle(ctx))
                } else if r < cfg.floor.sit_idle_stand_prob {
                    Transition::To(self.make_stand_idle(ctx))
                } else {
                    Transition::To(self.walk_to_corner(ctx))
                }
            }

            // ── LieIdle ──────────────────────────────────────────────
            State::LieIdle { duration, head_front, head_timer, .. } => {
                // Head-turn tick.
                if let Some(s) = self.tick_head_lie(e, *duration, *head_front, *head_timer, cfg) {
                    return Transition::To(s);
                }
                if e < *duration { return Transition::Stay; }
                // Forced outing.
                if !matches!(ctx.surface, Surface::Desktop { .. }) && self.outing_due(cfg) {
                    if let Some((win_id, side, landing_mode)) = ctx.attract_target {
                        self.record_outing(cfg);
                        return Transition::To(State::JumpRunup {
                            elapsed: 0.0,
                            target_win_id: win_id,
                            target_side: side,
                            landing_mode,
                        });
                    } else {
                        self.record_outing(cfg);
                    }
                }
                // At a window-top edge: sleep or back to sit.
                if ctx.at_edge {
                    if let Surface::WindowTop { .. } = ctx.surface {
                        return if self.rnd_bool(cfg.floor.edge_lie_to_sleep_prob) {
                            Transition::To(self.make_sleeping(ctx))
                        } else {
                            Transition::To(self.make_sit_idle(ctx))
                        };
                    }
                    // Desktop / WindowBottom edge: walk inward.
                    if matches!(ctx.surface, Surface::Desktop { .. } | Surface::WindowBottom { .. }) {
                        let dir = if ctx.surface_progress < 0.5 { Dir::Right } else { Dir::Left };
                        return Transition::To(State::Walking { dir, frame: 0, frame_elapsed: 0.0 });
                    }
                }
                // Spontaneous window attraction (Desktop only).
                if let Surface::Desktop { .. } = ctx.surface {
                    if let Some((win_id, side, _)) = ctx.attract_target {
                        if self.rnd_bool(cfg.jump.climb_attract_prob) {
                            let dir = match side {
                                Side::Right => Dir::Left,
                                Side::Left  => Dir::Right,
                            };
                            let _ = win_id;
                            return Transition::To(State::Walking { dir, frame: 0, frame_elapsed: 0.0 });
                        }
                    }
                }
                let r = self.rnd();
                if r < cfg.floor.lie_idle_sleep_prob {
                    Transition::To(self.make_sleeping(ctx))
                } else if r < cfg.floor.lie_idle_sit_prob {
                    Transition::To(self.make_sit_idle(ctx))
                } else {
                    Transition::To(self.walk_to_corner(ctx))
                }
            }

            // ── Sleeping ─────────────────────────────────────────────
            State::Sleeping { duration, head_front, head_timer, .. } => {
                // Head-turn tick.
                if let Some(s) = self.tick_head_sleep(e, *duration, *head_front, *head_timer, cfg) {
                    return Transition::To(s);
                }
                if e < *duration { return Transition::Stay; }
                // Forced outing.
                if !matches!(ctx.surface, Surface::Desktop { .. }) && self.outing_due(cfg) {
                    if let Some((win_id, side, landing_mode)) = ctx.attract_target {
                        self.record_outing(cfg);
                        return Transition::To(State::JumpRunup {
                            elapsed: 0.0,
                            target_win_id: win_id,
                            target_side: side,
                            landing_mode,
                        });
                    } else {
                        self.record_outing(cfg);
                    }
                }
                Transition::To(self.make_lie_idle(ctx))
            }

            // ── JumpRunup ────────────────────────────────────────────
            // Shows a "look up" pose (s-stand-up) for runup_duration, then launches
            // a parabolic jump (vx/vy filled by platform code at transition time).
            State::JumpRunup { target_win_id, target_side, landing_mode, .. } => {
                if e >= cfg.jump.runup_duration {
                    Transition::To(State::Airborne {
                        vx: 0.0, vy: 0.0,
                        target_win_id: *target_win_id,
                        target_side: *target_side,
                        landing_mode: *landing_mode,
                        target_cx: 0.0,
                        target_cy: 0.0,
                    })
                } else {
                    Transition::Stay
                }
            }

            // ── Wall entry ───────────────────────────────────────────
            State::WallEntry { .. } => {
                if e >= cfg.wall.entry_hold {
                    Transition::To(State::ClimbingUp { frame: 0, frame_elapsed: 0.0, wall_frames: 0 })
                } else {
                    Transition::Stay
                }
            }

            // ── Climbing Up ──────────────────────────────────────────
            State::ClimbingUp { wall_frames, .. } => {
                if ctx.at_edge {
                    if let Surface::WindowWall { side, .. } = ctx.surface {
                        return Transition::To(State::CornerTransitionSide {
                            elapsed: 0.0,
                            going_up: true,
                            side: *side,
                        });
                    }
                }
                if *wall_frames >= WALL_PAUSE_FRAMES && self.rnd_bool(cfg.wall.pause_prob) {
                    let dur = self.rnd_range(cfg.wall.pause_duration);
                    Transition::To(State::WallPause {
                        elapsed: 0.0,
                        duration: dur,
                        was_climbing_up: true,
                    })
                } else {
                    Transition::Stay
                }
            }

            // ── Climbing Down ────────────────────────────────────────
            State::ClimbingDown { wall_frames, .. } => {
                if ctx.at_edge {
                    // Reached the bottom of the wall — step onto WindowBottom.
                    let dir = match ctx.surface {
                        Surface::WindowWall { side: Side::Left, .. } => Dir::Right,
                        _ => Dir::Left,
                    };
                    return Transition::To(State::Walking { dir, frame: 0, frame_elapsed: 0.0 });
                }
                if *wall_frames >= WALL_PAUSE_FRAMES && self.rnd_bool(cfg.wall.pause_prob) {
                    let dur = self.rnd_range(cfg.wall.pause_duration);
                    Transition::To(State::WallPause {
                        elapsed: 0.0,
                        duration: dur,
                        was_climbing_up: false,
                    })
                } else {
                    Transition::Stay
                }
            }

            // ── WallPause ────────────────────────────────────────────
            State::WallPause { duration, was_climbing_up, .. } => {
                if e < *duration { return Transition::Stay; }
                if *was_climbing_up {
                    Transition::To(State::ClimbingUp { frame: 0, frame_elapsed: 0.0, wall_frames: 0 })
                } else {
                    Transition::To(State::ClimbingDown { frame: 0, frame_elapsed: 0.0, wall_frames: 0 })
                }
            }

            // ── Corner transitions ────────────────────────────────────
            State::CornerTransitionSide { going_up, side, .. } => {
                if e >= cfg.corner.side_corner_secs {
                    Transition::To(State::CornerTransitionFront {
                        elapsed: 0.0,
                        going_up: *going_up,
                        side: *side,
                    })
                } else {
                    Transition::Stay
                }
            }

            State::CornerTransitionFront { going_up, side, .. } => {
                if e < cfg.corner.front_corner_secs { return Transition::Stay; }
                if *going_up {
                    // Arrived at upper corner from the wall
                    if self.rnd_bool(cfg.corner.rest_prob) {
                        let dur = self.rnd_range(cfg.corner.rest_duration);
                        let lying = self.rnd_bool(cfg.corner.rest_lying_prob);
                        Transition::To(State::CornerRest { elapsed: 0.0, duration: dur, lying })
                    } else {
                        // Step onto the window top and walk inward
                        let dir = match side {
                            Side::Left => Dir::Right,
                            Side::Right => Dir::Left,
                        };
                        Transition::To(State::Walking { dir, frame: 0, frame_elapsed: 0.0 })
                    }
                } else {
                    // Came from window top → descend the wall
                    Transition::To(State::ClimbingDown { frame: 0, frame_elapsed: 0.0, wall_frames: 0 })
                }
            }

            // ── CornerRest ───────────────────────────────────────────
            State::CornerRest { duration, .. } => {
                if e < *duration { return Transition::Stay; }
                // Check for a nearby window to jump to (B: window-to-window movement).
                let forced = self.outing_due(cfg);
                if let Some((win_id, side, landing_mode)) = ctx.attract_target {
                    if forced || self.rnd_bool(cfg.corner.corner_jump_prob) {
                        self.record_outing(cfg);
                        return Transition::To(State::JumpRunup {
                            elapsed: 0.0,
                            target_win_id: win_id,
                            target_side: side,
                            landing_mode,
                        });
                    }
                } else if forced {
                    // No nearby window; reset timer to retry after the next interval.
                    self.record_outing(cfg);
                }
                // Decide: descend wall or walk inward on window top
                if self.rnd_bool(cfg.corner.rest_descend_prob) {
                    if let Surface::WindowUpperCorner { side, .. } = ctx.surface {
                        Transition::To(State::CornerTransitionFront {
                            elapsed: 0.0,
                            going_up: false,
                            side: *side,
                        })
                    } else {
                        Transition::To(self.walk_to_corner(ctx))
                    }
                } else {
                    let dir = match ctx.surface {
                        Surface::WindowUpperCorner { side: Side::Left, .. } => Dir::Right,
                        _ => Dir::Left,
                    };
                    Transition::To(State::Walking { dir, frame: 0, frame_elapsed: 0.0 })
                }
            }


            // ── Grabbed ──────────────────────────────────────────────
            State::Grabbed => Transition::Stay,

            // ── OneShot ──────────────────────────────────────────────
            // The engine drives frame advancement and sets `done`.
            // When done, return to `return_to`.
            State::OneShot { done, return_to, .. } => {
                if *done {
                    Transition::To(*return_to.clone())
                } else {
                    Transition::Stay
                }
            }
        }
    }

    fn on_surface_lost(&self, ctx: &BehaviorContext) -> State {
        State::Falling { vx: 0.0, vy: 0.0, shocked: ctx.config.floor.shocked_duration }
    }

    fn on_landed(&self, ctx: &BehaviorContext) -> State {
        if matches!(ctx.surface, Surface::WindowWall { .. }) {
            State::WallEntry { elapsed: 0.0 }
        } else {
            State::LandingStandUp { elapsed: 0.0 }
        }
    }
}
