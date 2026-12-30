//! The clock of the status line and its tick.
//!
//! The front end asks for one wake-up at the start of each minute
//! ([`until_next_minute`]) and hands the new time to
//! [`Presenter::tick_clock`]; an idle window wakes no more often than that.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::Presenter;
use crate::format::ClockInfo;

/// How long from `since_epoch` (wall-clock time) until the next minute
/// begins: the delay of the clock's next tick, aligned to the minute.
pub fn until_next_minute(since_epoch: Duration) -> Duration {
    let into = since_epoch.as_millis() % 60_000;
    Duration::from_millis((60_000 - into) as u64)
}

/// [`until_next_minute`] from the system clock now.
pub fn until_next_minute_now() -> Duration {
    until_next_minute(SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default())
}

impl Presenter {
    /// The clock's tick: the time now. True when the clock the status line
    /// shows changed, so that only it needs drawing again.
    pub fn tick_clock(&mut self, clock: ClockInfo) -> bool {
        let before = self.clock.clock();
        self.clock = clock;
        self.clock.clock() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tick_is_aligned_to_the_minute() {
        assert_eq!(until_next_minute(Duration::from_secs(120)), Duration::from_secs(60));
        assert_eq!(until_next_minute(Duration::from_millis(120_001)), Duration::from_millis(59_999));
        assert_eq!(until_next_minute(Duration::from_secs(179)), Duration::from_secs(1));
        assert!(until_next_minute_now() <= Duration::from_secs(60));
    }
}
