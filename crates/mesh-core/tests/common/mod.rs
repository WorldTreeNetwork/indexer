//! Test harness: in-memory peers joined by reliable ordered queues.
#![allow(dead_code)]

use std::collections::VecDeque;
use std::sync::Arc;

use index_format::*;
use mesh_core::*;
use sha2::{Digest as _, Sha256};

pub const CS: u32 = 16 * 1024;

pub fn key() -> SigningKey {
    SigningKey::from_bytes(&[7u8; 32])
}

pub fn rec(i: u64) -> Record {
    let mut h = [0u8; 20];
    h[..8].copy_from_slice(&i.to_le_bytes());
    Record {
        identifier: format!("item{i:06}"),
        infohash: h,
        title: format!("title {} word{} no{}", i % 13, i % 7, i),
        size: 1000 + i,
        mediatype: "texts".into(),
        collections: vec!["opensource".into()],
    }
}

/// Records `[from, to)` built as segments into `store`.
pub fn segments(
    store: &mut MemStore,
    cs: u32,
    first_seq: u64,
    from: u64,
    to: u64,
    per_seg: u32,
) -> Vec<SegmentDesc> {
    let cfg = BuildConfig {
        chunk_size: cs,
        max_entries: per_seg,
    };
    build_segments(
        cfg,
        first_seq,
        (from..to).map(|i| Entry::Live(rec(i))),
        store,
    )
    .unwrap()
}

pub fn sign(m: &Manifest) -> SignedManifest {
    m.sign(&key()).unwrap()
}

pub fn genesis(cs: u32, segs: Vec<SegmentDesc>) -> Manifest {
    let mut m = Manifest::genesis(key().verifying_key().to_bytes(), cs, 1_764_547_200);
    m.segments = segs;
    m
}

/// A manifest whose segments are synthetic (chunk refs only), for size tests.
pub fn synthetic(cs: u32, nchunks: usize) -> SignedManifest {
    let chunks: Vec<ChunkRef> = (0..nchunks)
        .map(|i| {
            let mut root = [0u8; 32];
            root[..8].copy_from_slice(&(i as u64).to_le_bytes());
            root[31] = 1;
            ChunkRef {
                root: ChunkId(root),
                sha1: [0; 20],
            }
        })
        .collect();
    let stream_len = nchunks as u64 * cs as u64;
    let seg = SegmentDesc {
        seq: 1,
        min_id: "a".into(),
        max_id: "b".into(),
        record_count: 1,
        stream_len,
        dir_offset: stream_len - 1,
        dir_len: 1,
        chunks,
    };
    sign(&genesis(cs, vec![seg]))
}

pub fn roots(segs: &[SegmentDesc]) -> Vec<ChunkId> {
    segs.iter()
        .flat_map(|s| s.chunks.iter().map(|c| c.root))
        .collect()
}

/// Store wrapper whose writes can be made to fail.
#[derive(Default)]
pub struct Flaky {
    pub inner: MemStore,
    pub fail: bool,
}
impl ChunkSource for Flaky {
    fn chunk(&self, id: &ChunkId) -> index_format::Result<Arc<[u8]>> {
        self.inner.chunk(id)
    }
}
impl ChunkSink for Flaky {
    fn put(&mut self, r: &ChunkRef, b: Vec<u8>) -> index_format::Result<()> {
        if self.fail {
            return Err(index_format::Error::Sink("flaky".into()));
        }
        self.inner.put(r, b)
    }
}

pub struct Link {
    pub ends: [(usize, SessionId); 2],
    /// Queue toward ends[d].
    pub q: [VecDeque<Vec<u8>>; 2],
    /// Do not deliver toward ends[d].
    pub hold: [bool; 2],
    /// Do not poll ends[d].
    pub mute: [bool; 2],
}

pub struct Net<S> {
    pub peers: Vec<Mesh<S>>,
    pub links: Vec<Link>,
    pub now: u64,
    pub trace: Sha256,
    pub log: Vec<(usize, usize, Vec<u8>)>, // (link, toward, msg)
}

pub fn cfg() -> MeshConfig {
    MeshConfig::default()
}

impl<S: ChunkSource + ChunkSink> Net<S> {
    pub fn new(peers: Vec<Mesh<S>>) -> Self {
        Net {
            peers,
            links: Vec::new(),
            now: 0,
            trace: Sha256::new(),
            log: Vec::new(),
        }
    }

    pub fn connect(&mut self, a: usize, b: usize, cap: usize) -> usize {
        let sa = self.peers[a].open_session(self.now, cap).unwrap();
        let sb = self.peers[b].open_session(self.now, cap).unwrap();
        self.links.push(Link {
            ends: [(a, sa), (b, sb)],
            q: Default::default(),
            hold: [false; 2],
            mute: [false; 2],
        });
        self.links.len() - 1
    }

    pub fn sid(&self, link: usize, end: usize) -> SessionId {
        self.links[link].ends[end].1
    }

    /// Poll and deliver until nothing moves.
    pub fn pump(&mut self) {
        loop {
            let mut moved = false;
            for l in 0..self.links.len() {
                for d in 0..2 {
                    // Poll ends[d], queue toward ends[1-d].
                    if self.links[l].mute[d] {
                        continue;
                    }
                    let (p, s) = self.links[l].ends[d];
                    while let Some(m) = self.peers[p].poll_transmit(s, self.now) {
                        assert!(
                            m.len() <= self.peers[p].send_limit(s).unwrap_or(usize::MAX).max(16384)
                        );
                        self.links[l].q[1 - d].push_back(m);
                        moved = true;
                    }
                }
                for t in 0..2 {
                    if self.links[l].hold[t] {
                        continue;
                    }
                    while let Some(m) = self.links[l].q[t].pop_front() {
                        let (p, s) = self.links[l].ends[t];
                        self.trace.update([l as u8, t as u8]);
                        self.trace.update((m.len() as u32).to_le_bytes());
                        self.trace.update(&m);
                        self.log.push((l, t, m.clone()));
                        self.peers[p].handle_message(s, &m, self.now);
                        moved = true;
                    }
                }
            }
            if !moved {
                return;
            }
        }
    }

    /// Advance time, fire due timers, pump.
    pub fn tick(&mut self, dt: u64) {
        self.now += dt;
        for p in &mut self.peers {
            if p.poll_timeout().is_some_and(|t| t <= self.now) {
                p.handle_timeout(self.now);
            }
        }
        self.pump();
    }

    /// Run in steps until `done` or `limit` ms pass.
    pub fn run_until(
        &mut self,
        step: u64,
        limit: u64,
        mut done: impl FnMut(&mut Self) -> bool,
    ) -> bool {
        self.pump();
        let end = self.now + limit;
        while self.now < end {
            if done(self) {
                return true;
            }
            self.tick(step);
        }
        done(self)
    }

    /// Drain a peer's events, hashing them into the trace.
    pub fn events(&mut self, p: usize) -> Vec<Event> {
        let mut v = Vec::new();
        while let Some(e) = self.peers[p].poll_event() {
            self.trace.update(format!("{p}:{e:?}").as_bytes());
            v.push(e);
        }
        v
    }
}

pub fn closed(evs: &[Event]) -> Vec<CloseReason> {
    evs.iter()
        .filter_map(|e| match e {
            Event::SessionClosed { reason, .. } => Some(reason.clone()),
            _ => None,
        })
        .collect()
}

/// A full peer and its store contents, from a manifest and the full store.
pub fn mesh_with(cfg: MeshConfig, seed: u8, store: MemStore) -> Mesh<MemStore> {
    Mesh::new(cfg, store, [seed; 32])
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
