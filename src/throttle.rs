//! Share one pacing schedule across files and kernel-to-buffered fallback.
use crate::display::Display;
use std::io;
use std::time::{Duration, Instant};

/// Allow a little scheduling jitter, but don't bank a whole stall's worth
/// of bandwidth. This matches the transfer loop's maximum 100 ms batch.
const MAX_CREDIT: f64 = 0.1;

#[derive(Default)]
pub struct Throttle {
    rate: u64,
    last: Option<Instant>,
    /// Positive for time still owed, negative for unused bandwidth.
    balance: f64,
}

impl Throttle {
    fn charge(&mut self, now: Instant, rate: u64, amount: u64) {
        if rate != self.rate {
            self.balance = 0.0;
            self.rate = rate;
        } else if let Some(last) = self.last {
            self.balance = (self.balance - now.duration_since(last).as_secs_f64()).max(-MAX_CREDIT);
        }
        self.last = Some(now);
        self.balance += amount as f64 / rate as f64;
    }

    pub fn before(&mut self, amount: u64, display: &mut Display) -> io::Result<()> {
        let rate = display.config.limit;
        if rate == 0 {
            *self = Self::default();
            return Ok(());
        }
        let start = Instant::now();
        self.charge(start, rate, amount);
        loop {
            display.check_cancelled()?;
            // Remote changes take effect immediately, including removal of a cap.
            if display.config.limit != rate {
                *self = Self::default();
                return Ok(());
            }
            let remaining = self.balance - start.elapsed().as_secs_f64();
            if remaining <= 0.0 {
                return Ok(());
            }
            std::thread::sleep(Duration::from_secs_f64(remaining.min(0.05)));
            display.tick(false)?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_credit_is_bounded_and_does_not_survive_a_rate_change() {
        let mut throttle = Throttle::default();
        let start = Instant::now();
        throttle.charge(start, 100, 10);
        let later = start + Duration::from_secs(60);
        throttle.charge(later, 100, 10);
        assert_eq!(throttle.balance, 0.0);
        throttle.charge(later, 100, 10);
        assert_eq!(throttle.balance, 0.1);
        throttle.charge(later, 50, 10);
        assert_eq!(throttle.balance, 0.2);
    }
}
