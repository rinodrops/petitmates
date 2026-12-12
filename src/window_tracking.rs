//! Window enumeration policy shared by both desktop runtimes.
use crate::{
    behavior::{State, Surface},
    physics::WinInfo,
};

#[derive(Default)]
pub(crate) struct WinListCache {
    pub wins: Vec<WinInfo>,
    pub ticks_until_refresh: u32,
}

pub(crate) fn surface_host_win_id(surface: &Surface) -> Option<u32> {
    match surface {
        Surface::WindowTop { win_id, .. }
        | Surface::WindowWall { win_id, .. }
        | Surface::WindowUpperCorner { win_id, .. }
        | Surface::WindowBottom { win_id, .. }
        | Surface::WindowInterior { win_id, .. } => Some(*win_id),
        _ => None,
    }
}

/// A resident retains its old Free Roam state, including a possible fall.
/// Only desktop pets participate. Dynamic motion takes priority regardless of order.
pub(crate) fn next_refresh_interval<'a>(
    pets: impl Iterator<Item = (&'a State, &'a Surface)>,
    wins: &[WinInfo],
    attract_dist: f64,
    near_interval: u32,
) -> u32 {
    let mut near = false;
    for (state, surface) in pets {
        if matches!(
            state,
            State::Falling { .. } | State::JumpRunup { .. } | State::Grabbed
        ) {
            return 1;
        }
        near = near
            || surface_host_win_id(surface).is_some()
            || match surface {
                Surface::Desktop { x } => wins.iter().any(|w| {
                    (0.0..attract_dist).contains(&(w.x - x))
                        || (0.0..attract_dist).contains(&(x - w.right()))
                }),
                _ => false,
            };
    }
    if near { near_interval } else { 150 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_roaming_pets_drive_window_refreshes() {
        let surface = Surface::Desktop { x: 5. };
        let windows = [WinInfo {
            id: 1,
            x: 10.,
            y: 0.,
            w: 100.,
            h: 60.,
        }];
        let falling = State::Falling {
            vx: 0.,
            vy: 1.,
            shocked: 0.,
        };
        let idle = State::LieIdle {
            elapsed: 0.,
            duration: 1.,
            head_front: false,
            head_timer: 0.,
        };
        let interval = |pets: Vec<(&State, &Surface)>| {
            next_refresh_interval(pets.into_iter(), &windows, 7., 5)
        };
        assert_eq!(interval(vec![]), 150);
        assert_eq!(interval(vec![(&idle, &surface)]), 5);
        assert_eq!(interval(vec![(&idle, &surface), (&falling, &surface)]), 1);
    }
}
