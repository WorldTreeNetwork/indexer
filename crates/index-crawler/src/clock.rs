//! Clocks so tests can record backoff without sleeping.

use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub trait Clock {
    fn now_unix(&mut self) -> u64;
    fn monotonic_ms(&mut self) -> u64;
    fn sleep(&mut self, delay: Duration);
}

/// Wall clock and real sleeps.
pub struct SystemClock {
    start: Instant,
}

impl SystemClock {
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
        }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn now_unix(&mut self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
    }

    fn monotonic_ms(&mut self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn sleep(&mut self, delay: Duration) {
        thread::sleep(delay);
    }
}

/// Frozen unix time. `sleep` records the delay and advances only the
/// monotonic clock, so a test can assert backoff without waiting.
#[derive(Clone, Debug)]
pub struct ManualClock {
    pub now: u64,
    pub mono: u64,
    pub sleeps: Vec<Duration>,
}

impl Default for ManualClock {
    fn default() -> Self {
        Self {
            now: 1_700_000_000,
            mono: 0,
            sleeps: Vec::new(),
        }
    }
}

impl Clock for ManualClock {
    fn now_unix(&mut self) -> u64 {
        self.now
    }

    fn monotonic_ms(&mut self) -> u64 {
        self.mono
    }

    fn sleep(&mut self, delay: Duration) {
        self.sleeps.push(delay);
        self.mono = self
            .mono
            .saturating_add(u64::try_from(delay.as_millis()).unwrap_or(u64::MAX));
    }
}
