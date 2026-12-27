//! One transient light cycle per open cage. Neither the clock nor a manual
//! override changes the authored layout, its walk surface, or desktop pets.
use super::{Framebuffer, VivariumConfig, compose::over_region, damage::Rect};
use chrono::{Datelike, Local, NaiveDateTime, Timelike};
use std::time::Instant;
mod hud;
mod text;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Mode {
    #[default]
    Auto,
    Day,
    Night,
}

impl Mode {
    fn daylight(self, hour: u32) -> bool {
        match self {
            Self::Auto => (7..18).contains(&hour),
            Self::Day => true,
            Self::Night => false,
        }
    }
}

#[derive(Default)]
pub(crate) struct Cycle {
    mode: Mode,
    last: Option<Instant>,
    darkness: f64,
    key: Option<hud::Key>,
    overlay: Option<Framebuffer>,
}

impl Cycle {
    pub fn select(&mut self, cfg: &VivariumConfig, point: (i32, i32)) -> bool {
        let Some(mode) = hud::hit(cfg, point) else {
            return false;
        };
        self.mode = mode;
        true
    }

    pub fn on_switch(cfg: &VivariumConfig, point: (i32, i32)) -> bool {
        hud::hit(cfg, point).is_some()
    }

    pub fn daylight(&self) -> bool {
        self.mode.daylight(Local::now().hour())
    }

    pub fn lamps_on(&self) -> bool {
        self.darkness < 0.5
    }

    fn advance(&mut self, instant: Instant, hour: u32) -> bool {
        let prev = self.darkness;
        let dt = self
            .last
            .replace(instant)
            .map_or(2.5, |t| instant.duration_since(t).as_secs_f64());
        let target = if self.mode.daylight(hour) { 0.0 } else { 1.0 };
        self.darkness += (target - self.darkness).clamp(-dt / 2.5, dt / 2.5);
        (prev * 255.).round() != (self.darkness * 255.).round()
    }

    // Repaint static scenes on a transition, modifier change, or clock minute.
    pub fn update(&mut self, cfg: &VivariumConfig, visible: bool, ja: bool) -> bool {
        let now = Local::now().naive_local();
        let mut dirty = self.advance(Instant::now(), now.hour());
        let key = visible.then(|| hud::Key::new(cfg, self.mode, ja, now));
        if self.key != key {
            self.overlay = key.as_ref().map(hud::draw);
            self.key = key;
            dirty = true;
        }
        dirty
    }

    pub(super) fn shade(&self, rgba: &mut [u8]) {
        let shade = (self.darkness * 255.).round() as u16;
        if shade > 0 {
            // Grade straight RGB, leaving the actual desktop and glass alpha intact.
            let [r, g, b] = [146, 111, 59].map(|v| 256 - (shade * v / 255));
            for px in rgba.chunks_exact_mut(4) {
                px[0] = (px[0] as u16 * r >> 8) as u8;
                px[1] = (px[1] as u16 * g >> 8) as u8;
                px[2] = (px[2] as u16 * b >> 8) as u8;
            }
        }
    }

    pub fn finish(&self, fb: &mut Framebuffer) {
        self.finish_region(fb, Rect::full(fb));
    }

    pub fn finish_region(&self, fb: &mut Framebuffer, clip: Rect) {
        for row in clip.rows(fb.w) { self.shade(&mut fb.rgba[row]); }
        if let Some(overlay) = &self.overlay {
            over_region(fb, overlay, clip);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_hours_override_and_resume() {
        let mut c = Cycle::default();
        let start = Instant::now();
        for (hour, day) in [(6, false), (7, true), (17, true), (18, false)] {
            assert_eq!(Mode::Auto.daylight(hour), day);
            assert!(Mode::Day.daylight(hour));
            assert!(!Mode::Night.daylight(hour));
        }
        c.advance(start, 17);
        assert!(c.lamps_on());
        c.advance(start + std::time::Duration::from_secs(1), 18);
        assert!(c.darkness > 0. && c.darkness < 0.5);
        c.advance(start + std::time::Duration::from_secs(90), 18);
        assert!(!c.lamps_on());
        let mut frame = Framebuffer {
            rgba: vec![250, 250, 250, 0, 250, 250, 250, 160],
            w: 2,
            h: 1,
        };
        let clip = Rect::full(&frame);
        c.finish_region(&mut frame, clip);
        assert_eq!((frame.rgba[3], frame.rgba[7]), (0, 160));
        assert!(frame.rgba[4] < frame.rgba[6] && frame.rgba[6] < 250);
        c.mode = Mode::Day;
        c.advance(start + std::time::Duration::from_secs(93), 20);
        assert_eq!(c.darkness, 0.);
    }
}
