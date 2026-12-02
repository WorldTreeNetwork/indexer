//! Announce and membership admission. Scrape never calls this.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// Key plus bucket. The map cap times this, plus the overflow bucket, is the
/// stated payload ceiling. Allocator slack is not part of the ceiling.
pub(crate) const SOURCE_ENTRY_MAX_BYTES: usize = 64;

pub(crate) fn source_payload_bound(cap: usize) -> usize {
    cap.saturating_add(1).saturating_mul(SOURCE_ENTRY_MAX_BYTES)
}

/// Socket address after IPv4-mapped IPv6 is folded to IPv4. Membership keys
/// use this, never `X-Forwarded-For` or the UDP IP field.
pub(crate) fn socket_ip(peer: SocketAddr) -> IpAddr {
    match peer.ip() {
        IpAddr::V6(v) => v.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v)),
        v4 => v4,
    }
}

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

/// IPv4, including an IPv4-mapped socket, is one address. IPv6 is the /64.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum SourceKey {
    V4(Ipv4Addr),
    V6([u8; 8]),
}

impl SourceKey {
    fn from_ip(ip: IpAddr) -> Self {
        match ip {
            IpAddr::V4(v) => SourceKey::V4(v),
            IpAddr::V6(v) => match v.to_ipv4_mapped() {
                Some(v4) => SourceKey::V4(v4),
                None => {
                    let mut prefix = [0u8; 8];
                    prefix.copy_from_slice(&v.octets()[..8]);
                    SourceKey::V6(prefix)
                }
            },
        }
    }
}

pub(crate) struct Gates {
    announce: Bucket,
    membership: Bucket,
    inflight: Arc<Semaphore>,
    per_source_per_sec: u32,
    source_cap: usize,
    sources: HashMap<SourceKey, Bucket>,
    overflow: Bucket,
}

impl Gates {
    pub fn new(
        announce_per_sec: u32,
        membership_per_sec: u32,
        per_source_per_sec: u32,
        inflight: usize,
        source_cap: usize,
    ) -> Self {
        let per_source = per_source_per_sec.min(membership_per_sec);
        debug_assert!(
            std::mem::size_of::<SourceKey>() + std::mem::size_of::<Bucket>()
                <= SOURCE_ENTRY_MAX_BYTES
        );
        debug_assert_eq!(source_payload_bound(4096), 4097 * SOURCE_ENTRY_MAX_BYTES);
        Gates {
            announce: Bucket::new(announce_per_sec),
            membership: Bucket::new(membership_per_sec),
            inflight: Arc::new(Semaphore::new(inflight)),
            per_source_per_sec: per_source,
            source_cap,
            sources: HashMap::new(),
            overflow: Bucket::new(per_source),
        }
    }

    /// One announce token. `false` means `retry later` and no table change.
    pub fn try_announce(&mut self, now_ms: u64) -> bool {
        self.announce.try_take(1, now_ms)
    }

    /// A per-source token, a global token, and an in-flight permit, or none.
    ///
    /// An empty source bucket spends neither a global token nor a permit.
    /// A source that still has a token does not lose it when the global
    /// bucket or the semaphore is what refuses.
    pub fn try_lookup(&mut self, now_ms: u64, source: IpAddr) -> Option<OwnedSemaphorePermit> {
        if self.inflight.available_permits() == 0 {
            return None;
        }
        let key = SourceKey::from_ip(source);
        if !self.source_available(&key, now_ms) {
            return None;
        }
        if self.membership.available(now_ms) < 1 {
            return None;
        }
        let permit = self.inflight.clone().try_acquire_owned().ok()?;
        if !self.membership.try_take(1, now_ms) {
            return None;
        }
        if !self.take_source(&key, now_ms) {
            self.membership.refund(1);
            return None;
        }
        Some(permit)
    }

    fn source_available(&self, key: &SourceKey, now: u64) -> bool {
        if let Some(bucket) = self.sources.get(key) {
            return bucket.available(now) >= 1;
        }
        if self.sources.len() < self.source_cap {
            return Bucket::new(self.per_source_per_sec).available(now) >= 1;
        }
        self.overflow.available(now) >= 1
    }

    fn take_source(&mut self, key: &SourceKey, now: u64) -> bool {
        if let Some(bucket) = self.sources.get_mut(key) {
            return bucket.try_take(1, now);
        }
        if self.sources.len() < self.source_cap {
            let mut bucket = Bucket::new(self.per_source_per_sec);
            if !bucket.try_take(1, now) {
                return false;
            }
            self.sources.insert(*key, bucket);
            return true;
        }
        self.overflow.try_take(1, now)
    }
}

struct Bucket {
    capacity: u32,
    tokens: u32,
    /// `u64::MAX` means the bucket has not been anchored to a clock yet.
    /// The first take anchors it to the `now` the caller passed, so a test
    /// can refill against a synthetic clock.
    last_refill_ms: u64,
}

impl Bucket {
    fn new(capacity: u32) -> Self {
        Bucket {
            capacity,
            tokens: capacity,
            last_refill_ms: u64::MAX,
        }
    }

    fn available(&self, now: u64) -> u32 {
        if self.capacity == 0 {
            return 0;
        }
        if self.last_refill_ms == u64::MAX || now.saturating_sub(self.last_refill_ms) >= 1000 {
            self.capacity
        } else {
            self.tokens
        }
    }

    fn try_take(&mut self, n: u32, now: u64) -> bool {
        if n == 0 || self.available(now) < n {
            return false;
        }
        if self.last_refill_ms == u64::MAX {
            self.last_refill_ms = now;
            self.tokens = self.capacity;
        } else if now.saturating_sub(self.last_refill_ms) >= 1000 {
            let elapsed = now.saturating_sub(self.last_refill_ms);
            let steps = elapsed / 1000;
            self.last_refill_ms = self
                .last_refill_ms
                .saturating_add(steps.saturating_mul(1000));
            self.tokens = self.capacity;
        }
        self.tokens -= n;
        true
    }

    fn refund(&mut self, n: u32) {
        self.tokens = self.tokens.saturating_add(n).min(self.capacity);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::size_of;

    fn ip4(n: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(10, 0, 0, n))
    }

    #[test]
    fn held_permit_does_not_spend_the_waiting_source() {
        let now = 5_000_000u64;
        let mut gates = Gates::new(100, 2, 1, 1, 16);
        let permit = gates.try_lookup(now, ip4(1)).expect("A admitted");
        assert_eq!(gates.membership.available(now), 1);
        assert!(gates.try_lookup(now, ip4(2)).is_none());
        assert_eq!(
            gates.membership.available(now),
            1,
            "the refusal spent a global token"
        );
        assert_eq!(gates.sources.len(), 1, "the waiting source was inserted");
        drop(permit);
        assert!(
            gates.try_lookup(now, ip4(2)).is_some(),
            "B is admitted once the permit returns, at the same timestamp"
        );
        assert_eq!(gates.membership.available(now), 0);
    }

    #[test]
    fn empty_global_does_not_insert_or_spend_the_waiting_source() {
        let now = 5_000_000u64;
        let mut gates = Gates::new(100, 1, 1, 4, 16);
        assert!(gates.try_lookup(now, ip4(1)).is_some());
        assert!(gates.try_lookup(now, ip4(2)).is_none());
        assert_eq!(gates.sources.len(), 1);
        assert_eq!(gates.membership.available(now), 0);
        assert!(gates.try_lookup(now + 1000, ip4(2)).is_some());
    }

    #[test]
    fn one_source_stops_while_another_still_has_the_global_window() {
        let now = 5_000_000u64;
        let mut gates = Gates::new(100, 4, 1, 8, 16);
        assert!(gates.try_lookup(now, ip4(1)).is_some());
        assert!(gates.try_lookup(now, ip4(1)).is_none());
        assert!(gates.try_lookup(now, ip4(2)).is_some());
        assert_eq!(gates.membership.available(now), 2);
    }

    #[test]
    fn ipv6_prefix_64_is_one_source() {
        let now = 5_000_000u64;
        let mut gates = Gates::new(100, 10, 1, 8, 16);
        let a: IpAddr = "2001:db8:1:2::1".parse().unwrap();
        let b: IpAddr = "2001:db8:1:2::ffff".parse().unwrap();
        let c: IpAddr = "2001:db8:1:3::1".parse().unwrap();
        assert!(gates.try_lookup(now, a).is_some());
        assert!(gates.try_lookup(now, b).is_none(), "same /64");
        assert!(gates.try_lookup(now, c).is_some(), "a different /64");
        assert_eq!(gates.sources.len(), 2);
    }

    #[test]
    fn ipv4_mapped_shares_the_v4_address() {
        let now = 5_000_000u64;
        let mut gates = Gates::new(100, 10, 1, 8, 16);
        let v4 = IpAddr::V4(Ipv4Addr::new(198, 51, 100, 4));
        let mapped = IpAddr::V6(Ipv4Addr::new(198, 51, 100, 4).to_ipv6_mapped());
        assert!(gates.try_lookup(now, v4).is_some());
        assert!(gates.try_lookup(now, mapped).is_none());
        assert_eq!(gates.sources.len(), 1);
    }

    #[test]
    fn source_map_stops_at_the_cap() {
        let now = 5_000_000u64;
        let mut gates = Gates::new(100, 100, 1, 64, 2);
        for i in 0..20u8 {
            let got = gates.try_lookup(now, ip4(i + 1));
            if i < 3 {
                assert!(got.is_some(), "source {i} should be admitted once");
            } else {
                assert!(got.is_none(), "source {i} shares the emptied overflow");
            }
        }
        assert_eq!(gates.sources.len(), 2);
    }

    #[test]
    fn overflow_stays_shared_across_a_refill() {
        let now = 5_000_000u64;
        let mut gates = Gates::new(100, 20, 1, 16, 1);
        let remembered = ip4(1);
        let overflow_c = ip4(3);
        let overflow_d = ip4(4);
        assert!(gates.try_lookup(now, remembered).is_some());
        assert!(gates.try_lookup(now, overflow_c).is_some());
        assert!(gates.try_lookup(now, overflow_d).is_none());
        assert_eq!(gates.sources.len(), 1);
        let later = now + 1000;
        assert!(gates.try_lookup(later, overflow_c).is_some());
        assert!(gates.try_lookup(later, overflow_d).is_none());
        assert!(gates.try_lookup(later, remembered).is_some());
        assert_eq!(gates.sources.len(), 1);
    }

    #[test]
    fn cap_zero_uses_only_the_overflow_bucket() {
        let now = 5_000_000u64;
        let mut gates = Gates::new(100, 10, 1, 8, 0);
        assert!(gates.try_lookup(now, ip4(1)).is_some());
        assert!(gates.try_lookup(now, ip4(2)).is_none());
        assert!(gates.sources.is_empty());
    }

    #[test]
    fn entry_payload_stays_inside_the_ceiling() {
        assert!(size_of::<SourceKey>() + size_of::<Bucket>() <= SOURCE_ENTRY_MAX_BYTES);
        assert_eq!(source_payload_bound(4096), 262208);
        assert_eq!(
            socket_ip(SocketAddr::from((Ipv4Addr::LOCALHOST, 9))),
            IpAddr::V4(Ipv4Addr::LOCALHOST)
        );
    }
}
