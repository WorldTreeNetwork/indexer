//! Announce and membership admission. Scrape never calls this.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::now_ms;

/// Holds a lookup inside the index so a second cold announce can miss the cap.
pub static TEST_MEMBERSHIP_DELAY_MS: AtomicU64 = AtomicU64::new(0);

static PAUSE_APPLY: AtomicBool = AtomicBool::new(false);
static APPLY_WAITING: AtomicUsize = AtomicUsize::new(0);

/// Block the apply step of in-flight lookups while `pause` is true.
pub fn test_pause_membership(pause: bool) {
    PAUSE_APPLY.store(pause, Ordering::SeqCst);
}

/// Lookups that have finished the index call and are waiting to apply.
pub fn test_membership_apply_waiting() -> usize {
    APPLY_WAITING.load(Ordering::SeqCst)
}

pub(crate) fn wait_before_apply() {
    if !PAUSE_APPLY.load(Ordering::SeqCst) {
        return;
    }
    APPLY_WAITING.fetch_add(1, Ordering::SeqCst);
    while PAUSE_APPLY.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(5));
    }
    APPLY_WAITING.fetch_sub(1, Ordering::SeqCst);
}

pub(crate) struct Gates {
    announce: Bucket,
    membership: Bucket,
    inflight: Arc<Semaphore>,
}

impl Gates {
    pub fn new(announce_per_sec: u32, membership_per_sec: u32, inflight: usize) -> Self {
        Gates {
            announce: Bucket::new(announce_per_sec),
            membership: Bucket::new(membership_per_sec),
            inflight: Arc::new(Semaphore::new(inflight)),
        }
    }

    /// One announce token. `false` means `retry later` and no table change.
    pub fn try_announce(&mut self, now_ms: u64) -> bool {
        self.announce.try_take(1, now_ms)
    }

    /// A membership token and an in-flight permit, or neither.
    pub fn try_lookup(&mut self, now_ms: u64) -> Option<OwnedSemaphorePermit> {
        let permit = self.inflight.clone().try_acquire_owned().ok()?;
        if self.membership.try_take(1, now_ms) {
            Some(permit)
        } else {
            None
        }
    }
}

struct Bucket {
    capacity: u32,
    tokens: u32,
    last_refill_ms: u64,
}

impl Bucket {
    fn new(capacity: u32) -> Self {
        Bucket {
            capacity,
            tokens: capacity,
            last_refill_ms: now_ms(),
        }
    }

    fn try_take(&mut self, n: u32, now: u64) -> bool {
        if self.capacity == 0 || n == 0 {
            return false;
        }
        let elapsed = now.saturating_sub(self.last_refill_ms);
        if elapsed >= 1000 {
            self.tokens = self.capacity;
            self.last_refill_ms = self.last_refill_ms.saturating_add(elapsed / 1000 * 1000);
        }
        if self.tokens >= n {
            self.tokens -= n;
            true
        } else {
            false
        }
    }
}
