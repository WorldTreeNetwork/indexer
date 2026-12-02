//! HTTP seed of last resort.
//!
//! mesh-core raises `Unavailable` once per Urgent episode. This policy turns
//! that into at most four fetches at a time, and after a failure re-arms
//! `want(root, Urgent)` five seconds later, at most eight times.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use index_format::ChunkId;

/// A body may be stored only when it is within the manifest chunk size.
/// A `Content-Length` above the cap fails the fetch before the body is kept.
pub fn body_within_chunk(chunk_size: u32, content_length: Option<u64>, body_len: usize) -> bool {
    if content_length.is_some_and(|n| n > u64::from(chunk_size)) {
        return false;
    }
    body_len <= chunk_size as usize
}

#[derive(Debug)]
pub struct Seed {
    max_inflight: usize,
    max_rearms: u8,
    backoff_ms: u64,
    inflight: BTreeSet<ChunkId>,
    queued: VecDeque<ChunkId>,
    /// Failures so far. The next re-arm is the `n`th.
    failures: BTreeMap<ChunkId, u8>,
    rearm_at: BTreeMap<ChunkId, u64>,
    given_up: BTreeSet<ChunkId>,
}

impl Seed {
    pub fn new(max_inflight: usize, max_rearms: u8, backoff_ms: u64) -> Self {
        Seed {
            max_inflight,
            max_rearms,
            backoff_ms,
            inflight: BTreeSet::new(),
            queued: VecDeque::new(),
            failures: BTreeMap::new(),
            rearm_at: BTreeMap::new(),
            given_up: BTreeSet::new(),
        }
    }

    pub fn production() -> Self {
        Seed::new(4, 8, 5_000)
    }

    /// Start a fetch, or remember the root until a slot frees.
    /// `None` means no new fetch (already going, queued, or given up).
    pub fn on_unavailable(&mut self, root: ChunkId) -> Option<ChunkId> {
        if self.inflight.contains(&root)
            || self.queued.contains(&root)
            || self.given_up.contains(&root)
            || self.rearm_at.contains_key(&root)
        {
            return None;
        }
        self.start(root)
    }

    pub fn on_success(&mut self, root: &ChunkId) -> Option<ChunkId> {
        self.inflight.remove(root);
        self.failures.remove(root);
        self.rearm_at.remove(root);
        self.promote()
    }

    /// A failed fetch, including a body longer than `chunk_size`.
    /// Returns the root of a fetch that took the freed slot, if any.
    pub fn on_failure(&mut self, root: ChunkId, now: u64) -> Option<ChunkId> {
        self.inflight.remove(&root);
        let n = self
            .failures
            .get(&root)
            .copied()
            .unwrap_or(0)
            .saturating_add(1);
        self.failures.insert(root, n);
        if n > self.max_rearms {
            self.given_up.insert(root);
            self.failures.remove(&root);
        } else {
            self.rearm_at
                .insert(root, now.saturating_add(self.backoff_ms));
        }
        self.promote()
    }

    /// Roots whose backoff has elapsed. The driver calls `want` on each.
    pub fn take_due(&mut self, now: u64) -> Vec<ChunkId> {
        let due: Vec<ChunkId> = self
            .rearm_at
            .iter()
            .filter(|(_, t)| **t <= now)
            .map(|(r, _)| *r)
            .collect();
        for r in &due {
            self.rearm_at.remove(r);
        }
        due
    }

    pub fn inflight(&self) -> usize {
        self.inflight.len()
    }

    fn start(&mut self, root: ChunkId) -> Option<ChunkId> {
        if self.inflight.len() >= self.max_inflight {
            self.queued.push_back(root);
            return None;
        }
        self.inflight.insert(root);
        Some(root)
    }

    fn promote(&mut self) -> Option<ChunkId> {
        while self.inflight.len() < self.max_inflight {
            let root = self.queued.pop_front()?;
            if self.given_up.contains(&root) || self.inflight.contains(&root) {
                continue;
            }
            self.inflight.insert(root);
            return Some(root);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(n: u8) -> ChunkId {
        let mut b = [0u8; 32];
        b[0] = n;
        ChunkId(b)
    }

    #[test]
    fn failure_rearms_after_five_seconds_at_most_eight_times() {
        let mut s = Seed::production();
        let r = root(1);
        assert_eq!(s.on_unavailable(r), Some(r));
        for i in 1..=8 {
            s.on_failure(r, i * 10);
            let due = s.take_due(i * 10 + 4_999);
            assert!(due.is_empty(), "not yet");
            assert_eq!(s.take_due(i * 10 + 5_000), vec![r]);
            assert_eq!(s.on_unavailable(r), Some(r));
        }
        s.on_failure(r, 100_000);
        assert!(
            s.take_due(u64::MAX).is_empty(),
            "the ninth re-arm does not happen"
        );
        assert!(s.on_unavailable(r).is_none());
    }

    #[test]
    fn four_fetches_at_once_and_a_long_body_is_a_failure() {
        let mut s = Seed::new(4, 8, 5_000);
        for i in 1..=4 {
            assert_eq!(s.on_unavailable(root(i)), Some(root(i)));
        }
        assert_eq!(s.on_unavailable(root(5)), None, "queued, not started");
        assert_eq!(s.inflight(), 4);
        assert_eq!(s.on_success(&root(1)), Some(root(5)));
        assert!(!body_within_chunk(16_384, Some(16_385), 0));
        assert!(!body_within_chunk(16_384, None, 16_385));
        assert!(body_within_chunk(16_384, Some(16_384), 16_384));
    }
}
