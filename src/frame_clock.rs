//! Keep the fractional part of each timer interval. The OS may deliver a
//! callback a little early, even when its nominal rate matches the target.
use std::time::Instant;

pub(crate) struct FrameClock {
    last: Instant,
    rate: u32,
    remainder: f64,
}

impl FrameClock {
    pub fn new() -> Self {
        Self {
            last: Instant::now(),
            rate: 0,
            remainder: 0.,
        }
    }

    /// At most one update per callback. Never catch up after suspension.
    pub fn advance(&mut self, now: Instant, rate: u32) -> Option<f64> {
        let rate = rate.clamp(1, 60);
        let period = 1. / f64::from(rate);
        let elapsed = now.duration_since(self.last).as_secs_f64();
        if elapsed > 0.3 {
            self.last = now;
            self.remainder = 0.;
            self.rate = rate;
            return Some(period);
        }
        if rate != self.rate {
            self.remainder = 0.;
        }
        self.rate = rate;
        let balance = elapsed + self.remainder - period;
        // At the native timer rate there is no faster callback to wait for.
        if rate < 60 && balance < -0.001 {
            return None;
        }
        self.last = now;
        self.remainder = if rate == 60 { 0. } else { balance % period };
        Some(elapsed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn timer_jitter_does_not_discard_alternate_frames_or_slow_time() {
        for rate in [10, 15, 30, 60] {
            let mut clock = FrameClock::new();
            let start = clock.last;
            let mut elapsed = 0.;
            let mut updates = 0;
            for n in 1..=600 {
                let jitter = if n % 2 == 0 { -0.0004 } else { 0.0004 };
                let now = start + Duration::from_secs_f64(n as f64 / 60. + jitter);
                if let Some(dt) = clock.advance(now, rate) {
                    elapsed += dt;
                    updates += 1;
                }
            }
            assert_eq!(updates, rate * 10);
            assert!((elapsed - 10.).abs() < 0.001);
        }
    }

    #[test]
    fn live_rate_switches_only_charge_real_elapsed_time() {
        let mut clock = FrameClock::new();
        let start = clock.last;
        let mut sum = 0.0;
        for (i, rate) in [60, 10, 30, 15, 60].into_iter().enumerate() {
            for n in 1..=60 {
                let now = start + Duration::from_secs_f64(i as f64 + n as f64 / 60.);
                sum += clock.advance(now, rate).unwrap_or_default();
            }
        }
        assert!((sum - 5.).abs() < 1e-6);
    }

    #[test]
    fn sleep_and_power_changes_reset_the_budget() {
        let mut clock = FrameClock::new();
        let mut now = clock.last;
        for rate in [60, 15, 60] {
            now += Duration::from_secs(10);
            assert_eq!(clock.advance(now, rate), Some(1. / rate as f64));
            now += Duration::from_millis(16);
            assert_eq!(clock.advance(now, 30), None);
            let dt = clock.advance(now + Duration::from_millis(18), 30).unwrap();
            assert!((dt - 0.034).abs() < 1e-6);
        }
    }
}
