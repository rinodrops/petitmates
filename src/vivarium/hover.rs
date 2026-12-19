//! Whole-window opacity. Hit testing and the cage's raster cache are independent.
use super::{VivariumConfig, ZOrder};
use std::time::{Duration, Instant};

const DWELL: Duration = Duration::from_millis(150);
const FADE: Duration = Duration::from_millis(150);
const RESTORE: Duration = Duration::from_millis(300);
const MIN_OPACITY: f64 = 0.10;

#[derive(Default)]
pub(crate) struct HoverFade {
    inside: bool,
    start: Option<Instant>,
    from: f64,
    amount: f64,
}

impl HoverFade {
    pub fn opacity(&self) -> f64 {
        MIN_OPACITY + (1.0 - self.amount) * (1.0 - MIN_OPACITY)
    }

    /// Only query native window stacking when hover can actually affect the cage.
    pub fn update(
        &mut self,
        now: Instant,
        cfg: &VivariumConfig,
        interacting: bool,
        exposed: impl FnOnce() -> bool,
    ) {
        if interacting || !cfg.enabled || cfg.keep_opaque_on_hover || cfg.z_order == ZOrder::Desktop
        {
            *self = Self::default();
            return;
        }

        let inside = exposed();
        if inside != self.inside {
            self.inside = inside;
            self.from = self.amount;
            // A quick return during restoration resumes from the displayed opacity.
            let delay = if inside && self.amount == 0.0 {
                DWELL
            } else {
                Duration::ZERO
            };
            self.start = Some(now + delay);
        }
        let Some(start) = self.start else { return };
        let (target, duration) = if inside { (1.0, FADE) } else { (0.0, RESTORE) };
        let distance = target - self.from;
        let seconds = duration.as_secs_f64() * distance.abs();
        let elapsed = now.saturating_duration_since(start).as_secs_f64();
        if elapsed >= seconds {
            self.amount = target;
            self.start = None;
        } else {
            let t = elapsed / seconds;
            self.amount = self.from + distance * t * t * (3.0 - 2.0 * t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crossing_then_dwelling_and_leaving() {
        let start = Instant::now();
        for z_order in [ZOrder::Front, ZOrder::Normal] {
            let cfg = VivariumConfig {
                z_order,
                ..Default::default()
            };
            let mut fade = HoverFade::default();
            let mut sample = |ms, over| {
                fade.update(start + Duration::from_millis(ms), &cfg, false, || over);
                (fade.opacity() * 100.0).round() as u8
            };
            assert_eq!(sample(0, true), 100);
            assert_eq!(sample(149, false), 100);
            assert_eq!(sample(400, true), 100);
            assert_eq!(sample(550, true), 100);
            assert_eq!(sample(625, true), 55);
            assert_eq!(sample(700, true), 10);
            assert_eq!(sample(1000, false), 10);
            assert_eq!(sample(1150, false), 55);
            assert_eq!(sample(1300, false), 100);
        }
    }

    #[test]
    fn changing_direction_preserves_the_current_frame() {
        let start = Instant::now();
        let cfg = VivariumConfig::default();
        let mut f = HoverFade::default();
        let mut sample = |ms, over| {
            f.update(start + Duration::from_millis(ms), &cfg, false, || over);
            f.opacity()
        };
        sample(0, true);
        let mid = sample(225, true);
        assert_eq!(sample(226, false), mid);
        let returning = sample(270, false);
        assert!(returning > mid);
        assert_eq!(sample(271, true), returning);
        assert!(sample(300, true) < returning);
    }

    #[test]
    fn interaction_hidden_desktop_and_opt_out_restore_immediately_and_rearm() {
        let cfg: VivariumConfig = toml::from_str("enabled = true").unwrap();
        let mut desktop = cfg.clone();
        desktop.z_order = ZOrder::Desktop;
        let mut hidden = cfg.clone();
        hidden.enabled = false;
        let off = toml::from_str("keep_opaque_on_hover = true").unwrap();
        for (options, busy) in [
            (&cfg, true),
            (&desktop, false),
            (&hidden, false),
            (&off, false),
        ] {
            let mut f = HoverFade::default();
            let start = Instant::now();
            let at = |ms| start + Duration::from_millis(ms);
            f.update(start, &cfg, false, || true);
            f.update(at(301), &cfg, false, || true);
            assert!(f.opacity() < 0.11);
            f.update(at(302), options, busy, || panic!("Unexpected hit test"));
            assert_eq!(f.opacity(), 1.0);
            f.update(at(310), &cfg, false, || true);
            f.update(at(450), &cfg, false, || true);
            assert_eq!(f.opacity(), 1.0);
        }
    }
}
