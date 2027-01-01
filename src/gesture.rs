//! Short, interruptible overlays on stable side poses. Keep this clock on
//! the pet, not the habitat, so changing modes cannot bypass the cooldown.
use crate::{
    behavior::{Dir, State, Surface},
    sprite_map::SpriteRef,
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Scene {
    Desktop,
    Cage,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    Alert,
    Look,
    Lick,
}

impl Action {
    fn for_pet(species: &str) -> Option<Self> {
        match species {
            "bearded_dragon" => Some(Self::Alert),
            "pond_turtle" => Some(Self::Look),
            "leopard_gecko" => Some(Self::Lick),
            _ => None,
        }
    }

    fn ends(self) -> [f64; 5] {
        match self {
            Self::Alert => [0.13, 0.25, 1.16, 1.36, 1.58],
            Self::Look => [0.23, 0.48, 1.36, 1.68, 1.95],
            Self::Lick => [0.075, 0.14, 0.27, 0.34, 0.42],
        }
    }
}

pub struct Gesture {
    context: Option<(Scene, Dir, Action)>,
    quiet: f64,
    cooldown: f64,
    playing: Option<f64>,
    rise_frames: usize,
}

impl Default for Gesture {
    fn default() -> Self {
        Self {
            context: None,
            quiet: 0.,
            cooldown: 5. + rand::random::<f64>() * 12.,
            playing: None,
            rise_frames: 0,
        }
    }
}

pub fn desktop_ready(state: &State, surface: &Surface, edge: bool) -> bool {
    !edge
        && matches!(surface, Surface::Desktop { .. } | Surface::WindowTop { .. })
        && matches!(
            state,
            State::StandIdle {
                bob_phase: false,
                ..
            } | State::Observing { .. }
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

impl Gesture {
    // Alert B reuses the closing and opening poses around the original
    // tail sequence. Latch the starting posture until playback finishes.
    pub fn prepare_alert(&mut self, enabled: bool, pose: &str) {
        if self.playing.is_none() {
            self.rise_frames = match (enabled, pose) {
                (true, "s-lie" | "s-relax-1" | "s-relax-2" | "s-relax-3") => 3,
                (true, "s-sit") => 1,
                _ => 0,
            };
        }
    }

    pub fn prepare_desktop(&mut self, enabled: bool, state: &State) {
        self.prepare_alert(
            enabled,
            match state {
                State::LieIdle { .. } => "s-lie",
                State::SitIdle { .. } => "s-sit",
                _ => "s-stand",
            },
        );
    }

    pub fn cancel(&mut self) {
        self.context = None;
        self.playing = None;
        self.quiet = 0.;
    }

    pub fn advance(
        &mut self,
        species: &str,
        scene: Scene,
        dir: Dir,
        dt: f64,
        ready: bool,
        curiosity: f64,
    ) {
        self.cooldown = (self.cooldown - dt).max(0.);
        let Some(action) = Action::for_pet(species).filter(|_| ready) else {
            self.cancel();
            return;
        };
        let context = (scene, dir, action);
        if self.context != Some(context) {
            self.cancel();
            self.context = Some(context);
        }
        if let Some(time) = self.playing {
            let padding = if action == Action::Alert {
                self.rise_frames as f64 / 15.
            } else {
                0.
            };
            self.playing = (time + dt < action.ends()[4] + 2. * padding).then_some(time + dt);
            return;
        }
        self.quiet += dt;
        if self.quiet >= 0.65 && self.cooldown <= 0. {
            self.playing = Some(0.);
            self.cooldown =
                (29. + rand::random::<f64>() * 31.) * (1.2 - 0.4 * curiosity.clamp(0., 1.));
        }
    }

    pub fn sprite(&self, scene: Scene, facing: Dir) -> Option<SpriteRef> {
        let (mode, dir, action) = self.context?;
        if mode != scene || facing != dir {
            return None;
        }
        let mut t = self.playing?;
        if action == Action::Alert && self.rise_frames > 0 {
            let padding = self.rise_frames as f64 / 15.;
            t -= padding;
            let end = action.ends()[4];
            if t < 0. || t >= end {
                let slot = if t < 0. {
                    3 - self.rise_frames + ((t + padding) * 15.) as usize
                } else {
                    2usize.saturating_sub(((t - end) * 15.) as usize)
                };
                return Some(SpriteRef {
                    name: ["s-settle", "s-sit", "s-stand-close"][slot.min(2)].into(),
                    mirror: dir == Dir::Right,
                });
            }
        }
        let slot = action.ends().iter().position(|end| t < *end)?;
        let i = [0, 1, 2, 1, 0][slot];
        Some(SpriteRef {
            name: format!("s-gesture-{i}"),
            mirror: dir == Dir::Right,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_modes_use_the_same_poses_and_keep_a_cooldown_after_interruptions() {
        for species in ["bearded_dragon", "pond_turtle", "leopard_gecko"] {
            for mode in [Scene::Cage, Scene::Desktop] {
                for fps in [10, 15, 30, 60] {
                    let mut g = Gesture {
                        cooldown: 0.,
                        ..Default::default()
                    };
                    let dt = 1. / f64::from(fps);
                    let mut sequence = vec![];
                    for _ in 0..fps * 10 {
                        g.advance(species, mode, Dir::Right, dt, true, 0.5);
                        if let Some(p) = g.sprite(mode, Dir::Right) {
                            assert!(p.mirror);
                            assert!(g.sprite(mode, Dir::Left).is_none());
                            sequence.push(p.name);
                        }
                    }
                    sequence.dedup();
                    let n = sequence.len();
                    assert!(n >= 3 && n <= 5);
                    assert_eq!(sequence[0], "s-gesture-0");
                    assert!(sequence.iter().any(|x| x == "s-gesture-2"));
                    assert!(g.cooldown > 10.);
                }
                for (scene, dir, ready) in [
                    (mode, Dir::Left, false),
                    (mode, Dir::Right, true),
                    (
                        if mode == Scene::Cage {
                            Scene::Desktop
                        } else {
                            Scene::Cage
                        },
                        Dir::Left,
                        true,
                    ),
                ] {
                    let mut g = Gesture {
                        cooldown: 0.,
                        ..Default::default()
                    };
                    g.advance(species, mode, Dir::Left, 0.7, true, 0.);
                    assert!(g.sprite(mode, Dir::Left).is_some());
                    g.advance(species, scene, dir, 0.02, ready, 0.);
                    assert!(g.playing.is_none());
                    assert!(g.cooldown > 0.);
                }
            }
        }
    }

    #[test]
    fn only_supported_dry_idle_poses_are_eligible() {
        let floor = Surface::Desktop { x: 300. };
        let idle = State::Observing {
            elapsed: 1.,
            duration: 5.,
        };
        assert!(desktop_ready(&idle, &floor, false));
        assert!(!desktop_ready(&idle, &floor, true));
        assert!(!desktop_ready(&idle, &Surface::Airborne, false));
        assert!(!desktop_ready(&State::Grabbed, &floor, false));
        assert!(!desktop_ready(
            &State::Falling {
                vx: 0.,
                vy: 0.,
                shocked: 1.
            },
            &floor,
            false
        ));
    }
}

#[cfg(test)]
mod alert_tests {
    use super::*;
    #[test]
    fn alert_b_returns_through_only_the_required_poses() {
        for (start, lead) in [
            ("s-stand", vec![]),
            ("s-sit", vec!["s-stand-close"]),
            ("s-lie", vec!["s-settle", "s-sit", "s-stand-close"]),
        ] {
            for scene in [Scene::Desktop, Scene::Cage] {
                let mut g = Gesture {
                    cooldown: 0.,
                    ..Default::default()
                };
                g.prepare_alert(true, start);
                let mut seen = vec![];
                for _ in 0..210 {
                    g.advance("bearded_dragon", scene, Dir::Left, 1. / 60., true, 0.5);
                    if let Some(p) = g.sprite(scene, Dir::Left) {
                        seen.push(p.name);
                    }
                }
                seen.dedup();
                let mut expected = lead.clone();
                expected.extend([
                    "s-gesture-0",
                    "s-gesture-1",
                    "s-gesture-2",
                    "s-gesture-1",
                    "s-gesture-0",
                ]);
                expected.extend(lead.iter().copied().rev());
                assert_eq!(seen, expected);
            }
        }
    }
}
