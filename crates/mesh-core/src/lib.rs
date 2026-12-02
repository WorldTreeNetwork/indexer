//! Sans-IO mesh core: peers trade verified index chunks over any transport
//! that gives reliable, ordered, whole-message delivery per session.
//!
//! Contract: `openspec/changes/add-mesh-core/` (design.md, spec delta).
//! The core has no threads, timers, sockets, randomness or async: the
//! embedder passes time (`now`, ms), entropy (a seed), and inbound bytes, and
//! pulls outbound messages per session ([`Mesh::poll_transmit`]) and events
//! ([`Mesh::poll_event`]). It builds natively and for `wasm32-unknown-unknown`.

pub mod wire;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::sync::Arc;

use index_format::{
    chunk_root, verify_chunk, ChunkId, ChunkRef, ChunkSink, ChunkSource, ManifestId,
    SignedManifest, VerifyingKey,
};
use sha2::{Digest as _, Sha256};

use wire::{Msg, Snapshot};

/// Segment digest: SHA-256 of `"mesh-core/segment/v1\0"` ‖ the segment's chunk roots.
pub type Digest = [u8; 32];
/// Session id assigned by the core; never reused within a `Mesh`.
pub type SessionId = u64;

pub const SEGMENT_DOMAIN: &[u8] = b"mesh-core/segment/v1\0";

/// Digest of a segment's chunk list.
pub fn segment_digest(chunks: &[ChunkRef]) -> Digest {
    let mut h = Sha256::new();
    h.update(SEGMENT_DOMAIN);
    for c in chunks {
        h.update(c.root.0);
    }
    h.finalize().into()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    Urgent,
    Background,
}

/// Every limit and timer. Defaults are the design's.
#[derive(Clone, Debug)]
pub struct MeshConfig {
    /// Largest message this side accepts (clamped to 16 KiB..=1 MiB and the transport).
    pub max_recv: usize,
    pub max_sessions: usize,
    pub per_session_inflight: usize,
    pub download_budget: u64,
    pub upload_budget: u64,
    pub progress_timeout_ms: u64,
    pub request_lifetime_ms: u64,
    pub retry_backoff_ms: u64,
    pub unavailable_after_ms: u64,
    pub urgent_budget_ms: u64,
    pub max_corrupt: u32,
    pub upload_queue: usize,
    pub upload_aging_ms: u64,
    pub upload_stall_ms: u64,
    /// Optional upload rate limit, bytes per second.
    pub upload_rate: Option<u64>,
    pub manifest_inflight: usize,
    pub manifest_uploads: usize,
    pub max_manifest_bytes: u64,
    pub control_budget: usize,
    pub max_wants: usize,
    pub max_events: usize,
}

impl Default for MeshConfig {
    fn default() -> Self {
        MeshConfig {
            max_recv: wire::MAX_RECV,
            max_sessions: 64,
            per_session_inflight: 4,
            download_budget: 8 << 20,
            upload_budget: 4 << 20,
            progress_timeout_ms: 5000,
            request_lifetime_ms: 20000,
            retry_backoff_ms: 5000,
            unavailable_after_ms: 2000,
            urgent_budget_ms: 8000,
            max_corrupt: 2,
            upload_queue: 16,
            upload_aging_ms: 3000,
            upload_stall_ms: 5000,
            upload_rate: None,
            manifest_inflight: 1,
            manifest_uploads: 1,
            max_manifest_bytes: 64 << 20,
            control_budget: 64 << 10,
            max_wants: 4096,
            max_events: 1024,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The manifest's chunk size exceeds the download or upload budget.
    ChunkTooLarge,
    /// A segment has more than `wire::MAX_SEGMENT_CHUNKS` chunks.
    SegmentTooLarge,
    /// `max_sessions` live sessions.
    TooManySessions,
    /// `max_wants` live wants.
    TooManyWants,
    /// A slot is held only by undrained events: drain events before retrying.
    EventsPending,
    /// Every manifest slot is in use by a live download.
    Busy,
    /// No open session with this id.
    NoSuchSession,
    /// Transport capacity below 16 KiB.
    CapacityTooSmall,
    /// No known manifest lists this chunk.
    UnknownChunk,
    /// Manifest or chunk failed verification.
    Format(index_format::Error),
    /// The store refused a write.
    Store(index_format::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for Error {}

pub type Result<T, E = Error> = core::result::Result<T, E>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CloseReason {
    /// Malformed, oversized or out-of-order message.
    Protocol(&'static str),
    Unsupported,
    SelfConnection,
    /// Reached the corruption limit.
    Misbehaving,
    /// Control output exceeded `control_budget`.
    TooSlow,
    /// Request ids exhausted.
    Exhausted,
    /// Closed by the embedder (no event is raised for this).
    Local,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManifestFailure {
    WrongId,
    TooLarge,
    Corrupt,
    Rejected,
    Timeout,
    SessionClosed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    ChunkStored {
        root: ChunkId,
        from: Option<SessionId>,
    },
    ChunkCorrupt {
        session: SessionId,
        root: ChunkId,
    },
    StoreFailed {
        root: ChunkId,
    },
    Unavailable {
        root: ChunkId,
    },
    PeerManifest {
        session: SessionId,
        id: ManifestId,
        sequence: u64,
    },
    ManifestReceived {
        session: SessionId,
        id: ManifestId,
        bytes: Vec<u8>,
    },
    ManifestFailed {
        session: SessionId,
        id: ManifestId,
        reason: ManifestFailure,
    },
    SessionClosed {
        session: SessionId,
        reason: CloseReason,
    },
}

/// Byte counters (design.md "Accounting").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Data payload bytes handed to the embedder.
    pub up: u64,
    /// Data payload bytes received.
    pub down: u64,
    /// `chunk_size` per chunk from this session that verified and was stored.
    pub verified_down: u64,
    /// Received payload bytes that were not used (subset of `down`).
    pub wasted: u64,
    pub manifest_up: u64,
    pub manifest_down: u64,
    pub manifest_wasted: u64,
    /// Non-payload bytes.
    pub wire_up: u64,
    pub wire_down: u64,
    pub chunks_up: u64,
    pub chunks_down: u64,
    pub corrupt: u64,
    pub timeouts: u64,
    /// Informational events dropped because the queue was full (totals only).
    pub events_dropped: u64,
}

// ------------------------------------------------------------------ internals

const OPTIMISTIC_RATE: u64 = 1 << 20; // fixed-point bytes/ms ×1024 for an unmeasured session

struct Reg {
    bytes: Arc<[u8]>,
    sequence: u64,
    digests: Vec<Digest>,
}

struct Seg {
    chunks: Vec<ChunkRef>,
    chunk_size: u32,
    refs: usize,
}

struct Want {
    wanted: bool,
    prio: Priority,
    tiebreak: u64,
    episode_start: u64,
    no_eligible_since: Option<u64>,
    raised: bool,
    pending_unavailable: bool,
    pending_store_failed: bool,
    /// Session → excluded until (u64::MAX = rest of the want).
    excluded: BTreeMap<SessionId, u64>,
    inflight: Option<(SessionId, u64)>,
}

#[derive(Clone, Copy)]
enum DlKind {
    Chunk {
        root: ChunkId,
        sha1: [u8; 20],
        chunk_size: u32,
    },
    Manifest {
        id: ManifestId,
    },
}

struct Dl {
    kind: DlKind,
    buf: Vec<u8>,
    total: Option<u64>,
    sent_at: u64,
    last_progress: u64,
}

#[derive(Clone, Copy)]
enum UpKind {
    Chunk(ChunkId),
    Manifest(ManifestId),
}

#[derive(Clone, Copy)]
struct Up {
    req: u64,
    kind: UpKind,
    offset: u64,
    queued_at: u64,
}

struct Active {
    up: Up,
    bytes: Arc<[u8]>,
    reserved: u64,
}

#[derive(Default)]
struct Out {
    announced: Option<Vec<u8>>,
    force: bool,
}

#[derive(Default)]
struct Remote {
    bits: Option<Vec<u8>>,
    outstanding: bool,
}

struct Peer {
    max_recv: usize,
    manifest: Option<(ManifestId, u64)>,
}

struct Session {
    open: bool,
    max_recv: usize,
    nonce: [u8; 8],
    tiebreak: u64,
    hello_sent: bool,
    peer: Option<Peer>,
    advertised_seq: Option<u64>,
    control: VecDeque<Vec<u8>>,
    control_bytes: usize,
    out: BTreeMap<Digest, Out>,
    dirty: BTreeSet<Digest>,
    remote: BTreeMap<Digest, Remote>,
    next_req: u64,
    highest_seen: u64,
    downloads: BTreeMap<u64, Dl>,
    queue: VecDeque<Up>,
    active: Option<Active>,
    last_polled: u64,
    stats: Stats,
    rate: Option<u64>,
    corrupt_strikes: u32,
}

impl Session {
    fn chunk_downloads(&self) -> usize {
        self.downloads
            .values()
            .filter(|d| matches!(d.kind, DlKind::Chunk { .. }))
            .count()
    }
}

fn bit(b: &[u8], i: usize) -> bool {
    b.get(i / 8).is_some_and(|x| x >> (i % 8) & 1 == 1)
}
fn set_bit(b: &mut [u8], i: usize, v: bool) {
    if v {
        b[i / 8] |= 1 << (i % 8);
    } else {
        b[i / 8] &= !(1 << (i % 8));
    }
}

/// The mesh state machine over a chunk store `S`.
pub struct Mesh<S> {
    cfg: MeshConfig,
    store: S,
    rng: u64,
    manifests: BTreeMap<ManifestId, Reg>,
    digests: BTreeMap<Digest, Seg>,
    locate: BTreeMap<ChunkId, Vec<(Digest, u32)>>,
    held: BTreeSet<ChunkId>,
    wants: BTreeMap<ChunkId, Want>,
    sessions: BTreeMap<SessionId, Session>,
    next_sid: SessionId,
    reserved_down: u64,
    reserved_up: u64,
    manifest_slots: usize,
    manifest_events: usize,
    manifest_uploads: usize,
    critical: VecDeque<Event>,
    info: VecDeque<Event>,
    totals: Stats,
    tokens: u64,
    tokens_at: u64,
    rr_last: SessionId,
    closing: Vec<(SessionId, CloseReason)>,
    last_now: u64,
    reschedule: bool,
}

impl<S: ChunkSource + ChunkSink> Mesh<S> {
    pub fn new(cfg: MeshConfig, store: S, seed: [u8; 32]) -> Self {
        let mut rng = 0x9E37_79B9_7F4A_7C15u64;
        for c in seed.chunks(8) {
            rng ^= u64::from_le_bytes(c.try_into().unwrap());
            rng = rng.rotate_left(17).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        }
        let tokens = cfg.upload_rate.unwrap_or(0);
        Mesh {
            cfg,
            store,
            rng,
            manifests: BTreeMap::new(),
            digests: BTreeMap::new(),
            locate: BTreeMap::new(),
            held: BTreeSet::new(),
            wants: BTreeMap::new(),
            sessions: BTreeMap::new(),
            next_sid: 1,
            reserved_down: 0,
            reserved_up: 0,
            manifest_slots: 0,
            manifest_events: 0,
            manifest_uploads: 0,
            critical: VecDeque::new(),
            info: VecDeque::new(),
            totals: Stats::default(),
            tokens,
            tokens_at: 0,
            rr_last: 0,
            closing: Vec::new(),
            last_now: 0,
            reschedule: false,
        }
    }

    /// SplitMix64.
    fn rand(&mut self) -> u64 {
        self.rng = self.rng.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.rng;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn config(&self) -> &MeshConfig {
        &self.cfg
    }

    /// Read-only store access; writes go through `mark_have` / `insert_chunk` / `evict`.
    pub fn store(&self) -> &S {
        &self.store
    }

    /// Mutable store access for the embedder's own maintenance. Every change to
    /// what it holds must be reported with `mark_have` or `evict`.
    pub fn store_mut(&mut self) -> &mut S {
        &mut self.store
    }

    pub fn holds(&self, root: &ChunkId) -> bool {
        self.held.contains(root)
    }

    /// Currently reserved (download, upload) bytes.
    pub fn reservations(&self) -> (u64, u64) {
        (self.reserved_down, self.reserved_up)
    }

    // ------------------------------------------------------------- manifests

    /// Verify with the trusted key and index the manifest's segments.
    pub fn add_manifest(
        &mut self,
        m: &SignedManifest,
        key: &VerifyingKey,
        now: u64,
    ) -> Result<ManifestId> {
        self.last_now = now;
        let man = m.verify(key).map_err(Error::Format)?;
        if man.chunk_size as u64 > self.cfg.download_budget.min(self.cfg.upload_budget) {
            return Err(Error::ChunkTooLarge);
        }
        if man
            .segments
            .iter()
            .any(|s| s.chunks.len() > wire::MAX_SEGMENT_CHUNKS)
        {
            return Err(Error::SegmentTooLarge);
        }
        let id = m.id();
        if self.manifests.contains_key(&id) {
            return Ok(id);
        }
        let mut digs = Vec::new();
        let mut fresh = Vec::new();
        for seg in &man.segments {
            let d = segment_digest(&seg.chunks);
            if digs.contains(&d) {
                continue;
            }
            digs.push(d);
            let e = self.digests.entry(d).or_insert_with(|| {
                fresh.push(d);
                Seg {
                    chunks: seg.chunks.clone(),
                    chunk_size: man.chunk_size,
                    refs: 0,
                }
            });
            e.refs += 1;
        }
        for d in &fresh {
            for (i, c) in self.digests[d].chunks.iter().enumerate() {
                self.locate.entry(c.root).or_default().push((*d, i as u32));
            }
        }
        let newest_before = self.newest().map(|(_, s)| s);
        self.manifests.insert(
            id,
            Reg {
                bytes: m.as_bytes().into(),
                sequence: man.sequence,
                digests: digs,
            },
        );
        let advertise = newest_before.is_none_or(|s| man.sequence > s);
        let sids: Vec<SessionId> = self.open_sids();
        for sid in sids {
            let s = self.sessions.get_mut(&sid).unwrap();
            for d in &fresh {
                s.remote.insert(
                    *d,
                    Remote {
                        outstanding: true,
                        ..Remote::default()
                    },
                );
                s.dirty.insert(*d);
            }
            let send_adv =
                advertise && s.hello_sent && s.advertised_seq.is_none_or(|x| man.sequence > x);
            for d in &fresh {
                self.push_control(sid, Msg::HaveRequest { digest: *d });
            }
            if send_adv {
                self.sessions.get_mut(&sid).unwrap().advertised_seq = Some(man.sequence);
                self.push_control(
                    sid,
                    Msg::Advertise {
                        id,
                        sequence: man.sequence,
                    },
                );
            }
        }
        self.schedule(now);
        self.reap(now);
        Ok(id)
    }

    /// Stop serving a manifest; withdraw and drop digests nothing else uses.
    pub fn remove_manifest(&mut self, id: &ManifestId, now: u64) {
        self.last_now = now;
        let Some(reg) = self.manifests.remove(id) else {
            return;
        };
        for d in reg.digests {
            let seg = self.digests.get_mut(&d).unwrap();
            seg.refs -= 1;
            if seg.refs > 0 {
                continue;
            }
            let seg = self.digests.remove(&d).unwrap();
            for (i, c) in seg.chunks.iter().enumerate() {
                if let Some(v) = self.locate.get_mut(&c.root) {
                    v.retain(|&(dd, ii)| !(dd == d && ii == i as u32));
                    if v.is_empty() {
                        self.locate.remove(&c.root);
                    }
                }
            }
            for sid in self.open_sids() {
                let s = self.sessions.get_mut(&sid).unwrap();
                s.remote.remove(&d);
                s.dirty.remove(&d);
                let had = s.out.remove(&d).is_some_and(|o| o.announced.is_some());
                if had {
                    let nchunks = seg.chunks.len() as u64;
                    self.push_control(
                        sid,
                        Msg::HaveSnapshot {
                            digest: d,
                            nchunks,
                            body: Snapshot::List(Vec::new()),
                        },
                    );
                }
            }
        }
        // Cancel downloads of chunks no remaining manifest lists.
        let mut cancel = Vec::new();
        for (&sid, s) in &self.sessions {
            for (&req, dl) in &s.downloads {
                if let DlKind::Chunk { root, .. } = dl.kind {
                    if !self.locate.contains_key(&root) {
                        cancel.push((sid, req));
                    }
                }
            }
        }
        for (sid, req) in cancel {
            self.end_chunk_download(sid, req, true);
        }
        self.schedule(now);
        self.reap(now);
    }

    fn newest(&self) -> Option<(ManifestId, u64)> {
        self.manifests
            .iter()
            .map(|(id, r)| (*id, r.sequence))
            .max_by_key(|&(id, s)| (s, id))
    }

    fn chunk_info(&self, root: &ChunkId) -> Option<(ChunkRef, u32)> {
        let &(d, i) = self.locate.get(root)?.first()?;
        let seg = &self.digests[&d];
        Some((seg.chunks[i as usize], seg.chunk_size))
    }

    // ----------------------------------------------------------------- store

    /// Chunks the embedder already verified into the store (trusted).
    pub fn mark_have(&mut self, roots: impl IntoIterator<Item = ChunkId>, now: u64) {
        self.last_now = now;
        for r in roots {
            if self.held.insert(r) {
                self.touch(&r);
                self.satisfied(r);
            }
        }
        self.schedule(now);
        self.reap(now);
    }

    /// The embedder dropped a chunk from the store.
    pub fn evict(&mut self, root: ChunkId, now: u64) {
        self.last_now = now;
        if self.held.remove(&root) {
            self.touch(&root);
        }
        self.schedule(now);
        self.reap(now);
    }

    /// Verify, store and announce a chunk fetched elsewhere (e.g. HTTP).
    pub fn insert_chunk(&mut self, bytes: Vec<u8>, now: u64) -> Result<ChunkId> {
        self.last_now = now;
        let root = chunk_root(&bytes);
        let (r, cs) = self.chunk_info(&root).ok_or(Error::UnknownChunk)?;
        verify_chunk(&r, cs, &bytes).map_err(Error::Format)?;
        self.store.put(&r, bytes).map_err(Error::Store)?;
        if self.held.insert(root) {
            self.touch(&root);
        }
        self.push_info(Event::ChunkStored { root, from: None });
        self.satisfied(root);
        self.schedule(now);
        self.reap(now);
        Ok(root)
    }

    /// Mark availability dirty for every digest listing `root`.
    fn touch(&mut self, root: &ChunkId) {
        let Some(locs) = self.locate.get(root) else {
            return;
        };
        for s in self.sessions.values_mut().filter(|s| s.open) {
            for (d, _) in locs {
                s.dirty.insert(*d);
            }
        }
    }

    /// A wanted chunk is now held: end the want and its open request.
    fn satisfied(&mut self, root: ChunkId) {
        let Some(w) = self.wants.get_mut(&root) else {
            return;
        };
        w.wanted = false;
        if let Some((sid, req)) = w.inflight.take() {
            self.end_chunk_download(sid, req, true);
        }
        self.gc_want(&root);
    }

    fn gc_want(&mut self, root: &ChunkId) {
        if let Some(w) = self.wants.get(root) {
            if !w.wanted && !w.pending_unavailable && !w.pending_store_failed {
                self.wants.remove(root);
            }
        }
    }

    // ----------------------------------------------------------------- wants

    pub fn want(&mut self, root: ChunkId, prio: Priority, now: u64) -> Result<()> {
        self.last_now = now;
        if self.held.contains(&root) {
            return Ok(());
        }
        if !self.wants.contains_key(&root) && self.wants.len() >= self.cfg.max_wants {
            return Err(if self.wants.values().any(|w| !w.wanted) {
                Error::EventsPending
            } else {
                Error::TooManyWants
            });
        }
        let tb = self.rand();
        let w = self.wants.entry(root).or_insert(Want {
            wanted: false,
            prio,
            tiebreak: tb,
            episode_start: now,
            no_eligible_since: None,
            raised: false,
            pending_unavailable: false,
            pending_store_failed: false,
            excluded: BTreeMap::new(),
            inflight: None,
        });
        if !w.wanted || w.raised {
            w.episode_start = now;
            w.no_eligible_since = None;
            w.raised = false;
        }
        if !w.wanted {
            w.excluded.clear();
        }
        w.wanted = true;
        w.prio = prio;
        self.schedule(now);
        self.reap(now);
        Ok(())
    }

    pub fn unwant(&mut self, root: ChunkId, now: u64) {
        self.last_now = now;
        if let Some(w) = self.wants.get_mut(&root) {
            w.wanted = false;
            if let Some((sid, req)) = w.inflight.take() {
                self.end_chunk_download(sid, req, true);
            }
            self.gc_want(&root);
        }
        self.schedule(now);
        self.reap(now);
    }

    // -------------------------------------------------------------- sessions

    pub fn open_session(&mut self, now: u64, transport_capacity: usize) -> Result<SessionId> {
        self.last_now = now;
        if transport_capacity < wire::MIN_RECV {
            return Err(Error::CapacityTooSmall);
        }
        if self.sessions.len() >= self.cfg.max_sessions {
            return Err(if self.sessions.values().any(|s| !s.open) {
                Error::EventsPending
            } else {
                Error::TooManySessions
            });
        }
        let sid = self.next_sid;
        self.next_sid += 1;
        let max_recv = self
            .cfg
            .max_recv
            .min(transport_capacity)
            .clamp(wire::MIN_RECV, wire::MAX_RECV);
        let nonce = self.rand().to_le_bytes();
        let tiebreak = self.rand();
        let dirty = self.digests.keys().copied().collect();
        self.sessions.insert(
            sid,
            Session {
                open: true,
                max_recv,
                nonce,
                tiebreak,
                hello_sent: false,
                peer: None,
                advertised_seq: None,
                control: VecDeque::new(),
                control_bytes: 0,
                out: BTreeMap::new(),
                dirty,
                remote: BTreeMap::new(),
                next_req: 1,
                highest_seen: 0,
                downloads: BTreeMap::new(),
                queue: VecDeque::new(),
                active: None,
                last_polled: now,
                stats: Stats::default(),
                rate: None,
                corrupt_strikes: 0,
            },
        );
        Ok(sid)
    }

    /// The embedder closes a session (transport gone). Raises no event.
    pub fn close_session(&mut self, sid: SessionId, now: u64) {
        self.last_now = now;
        if self.sessions.get(&sid).is_some_and(|s| s.open) {
            self.close(sid, CloseReason::Local);
        }
        self.schedule(now);
        self.reap(now);
    }

    fn open_sids(&self) -> Vec<SessionId> {
        self.sessions
            .iter()
            .filter(|(_, s)| s.open)
            .map(|(k, _)| *k)
            .collect()
    }

    /// Largest message we may send on this session now.
    pub fn send_limit(&self, sid: SessionId) -> Option<usize> {
        let s = self.sessions.get(&sid).filter(|s| s.open)?;
        Some(s.peer.as_ref().map_or(wire::MIN_RECV, |p| p.max_recv))
    }

    pub fn session_stats(&self, sid: SessionId) -> Option<Stats> {
        self.sessions.get(&sid).map(|s| s.stats)
    }

    pub fn totals(&self) -> Stats {
        self.totals
    }

    fn close(&mut self, sid: SessionId, reason: CloseReason) {
        let Some(mut s) = self.sessions.remove(&sid) else {
            return;
        };
        if !s.open {
            self.sessions.insert(sid, s);
            return;
        }
        s.open = false;
        for (_, dl) in std::mem::take(&mut s.downloads) {
            match dl.kind {
                DlKind::Chunk {
                    root, chunk_size, ..
                } => {
                    self.reserved_down -= chunk_size as u64;
                    if let Some(w) = self.wants.get_mut(&root) {
                        w.inflight = None;
                    }
                }
                DlKind::Manifest { id } => {
                    self.manifest_events += 1;
                    self.critical.push_back(Event::ManifestFailed {
                        session: sid,
                        id,
                        reason: ManifestFailure::SessionClosed,
                    });
                }
            }
        }
        if let Some(a) = s.active.take() {
            self.release_upload(&a);
        }
        s.queue.clear();
        s.control.clear();
        s.out.clear();
        s.remote.clear();
        s.dirty.clear();
        for w in self.wants.values_mut() {
            w.excluded.remove(&sid);
        }
        if reason != CloseReason::Local {
            self.critical.push_back(Event::SessionClosed {
                session: sid,
                reason,
            });
            self.sessions.insert(sid, s); // tombstone holds the slot until drained
        }
        self.reschedule = true;
    }

    fn reap(&mut self, now: u64) {
        while !self.closing.is_empty() {
            for (sid, r) in std::mem::take(&mut self.closing) {
                self.close(sid, r);
            }
            self.schedule(now);
        }
    }

    fn push_control(&mut self, sid: SessionId, m: Msg) {
        let budget = self.cfg.control_budget;
        let Some(s) = self.sessions.get_mut(&sid).filter(|s| s.open) else {
            return;
        };
        let b = m.encode();
        s.control_bytes += b.len();
        s.control.push_back(b);
        if s.control_bytes > budget {
            self.closing.push((sid, CloseReason::TooSlow));
        }
    }

    fn push_info(&mut self, e: Event) {
        if self.info.len() >= self.cfg.max_events {
            self.info.pop_front();
            self.totals.events_dropped += 1;
        }
        self.info.push_back(e);
    }

    // ---------------------------------------------------------------- events

    /// Critical events first (FIFO), then informational. Draining frees the
    /// slots that undrained events hold.
    pub fn poll_event(&mut self) -> Option<Event> {
        if let Some(e) = self.critical.pop_front() {
            match &e {
                Event::ManifestReceived { .. } | Event::ManifestFailed { .. } => {
                    self.manifest_slots -= 1;
                    self.manifest_events -= 1;
                }
                Event::SessionClosed { session, .. } => {
                    self.sessions.remove(session);
                }
                Event::Unavailable { root } => {
                    if let Some(w) = self.wants.get_mut(root) {
                        w.pending_unavailable = false;
                    }
                    let r = *root;
                    self.gc_want(&r);
                }
                Event::StoreFailed { root } => {
                    if let Some(w) = self.wants.get_mut(root) {
                        w.pending_store_failed = false;
                    }
                    let r = *root;
                    self.gc_want(&r);
                }
                _ => {}
            }
            self.reschedule = true;
            return Some(e);
        }
        self.info.pop_front()
    }

    // --------------------------------------------------------------- manifest

    /// Fetch a manifest by id from a session. One manifest slot per request,
    /// held until its terminal event is drained.
    pub fn request_manifest(&mut self, sid: SessionId, id: ManifestId, now: u64) -> Result<()> {
        self.last_now = now;
        if !self.sessions.get(&sid).is_some_and(|s| s.open) {
            return Err(Error::NoSuchSession);
        }
        if self.manifest_slots >= self.cfg.manifest_inflight {
            return Err(if self.manifest_events > 0 {
                Error::EventsPending
            } else {
                Error::Busy
            });
        }
        let Some(req) = self.alloc_req(sid) else {
            self.reap(now);
            return Err(Error::NoSuchSession);
        };
        self.manifest_slots += 1;
        let s = self.sessions.get_mut(&sid).unwrap();
        s.downloads.insert(
            req,
            Dl {
                kind: DlKind::Manifest { id },
                buf: Vec::new(),
                total: None,
                sent_at: now,
                last_progress: now,
            },
        );
        self.push_control(sid, Msg::ManifestRequest { req, id });
        self.reap(now);
        Ok(())
    }

    fn alloc_req(&mut self, sid: SessionId) -> Option<u64> {
        let s = self.sessions.get_mut(&sid)?;
        if s.next_req == u64::MAX {
            self.closing.push((sid, CloseReason::Exhausted));
            return None;
        }
        let r = s.next_req;
        s.next_req += 1;
        Some(r)
    }

    fn manifest_done(
        &mut self,
        sid: SessionId,
        req: u64,
        outcome: core::result::Result<Vec<u8>, ManifestFailure>,
        cancel: bool,
    ) {
        let Some(dl) = self
            .sessions
            .get_mut(&sid)
            .and_then(|s| s.downloads.remove(&req))
        else {
            return;
        };
        let DlKind::Manifest { id } = dl.kind else {
            unreachable!()
        };
        if cancel {
            self.push_control(sid, Msg::Cancel { req });
        }
        self.manifest_events += 1;
        self.critical.push_back(match outcome {
            Ok(bytes) => Event::ManifestReceived {
                session: sid,
                id,
                bytes,
            },
            Err(reason) => Event::ManifestFailed {
                session: sid,
                id,
                reason,
            },
        });
    }

    // -------------------------------------------------------------- inbound

    /// One whole message from a session. Protocol errors close the session.
    pub fn handle_message(&mut self, sid: SessionId, bytes: &[u8], now: u64) {
        self.last_now = now;
        let Some(s) = self.sessions.get(&sid).filter(|s| s.open) else {
            return;
        };
        if bytes.len() > s.max_recv {
            self.protocol(sid, "message larger than max_recv");
        } else {
            match Msg::decode(bytes) {
                Err(e) => self.protocol(sid, e.0),
                Ok(m) => {
                    let payload = match &m {
                        Msg::Data { bytes, .. } | Msg::ManifestData { bytes, .. } => bytes.len(),
                        _ => 0,
                    };
                    let hdr = (bytes.len() - payload) as u64;
                    self.sessions.get_mut(&sid).unwrap().stats.wire_down += hdr;
                    self.totals.wire_down += hdr;
                    self.dispatch(sid, m, now);
                }
            }
        }
        self.schedule(now);
        self.reap(now);
    }

    fn protocol(&mut self, sid: SessionId, why: &'static str) {
        self.closing.push((sid, CloseReason::Protocol(why)));
    }

    fn dispatch(&mut self, sid: SessionId, m: Msg, now: u64) {
        let s = self.sessions.get_mut(&sid).unwrap();
        if matches!(m, Msg::Extension(_)) {
            return;
        }
        if s.peer.is_none() && !matches!(m, Msg::Hello { .. }) {
            return self.protocol(sid, "first message must be Hello");
        }
        match m {
            Msg::Extension(_) => {}
            Msg::Hello {
                version,
                max_recv,
                nonce,
                manifest,
            } => {
                if s.peer.is_some() {
                    return self.protocol(sid, "second Hello");
                }
                if version != wire::VERSION {
                    self.closing.push((sid, CloseReason::Unsupported));
                    return;
                }
                if !(wire::MIN_RECV as u64..=wire::MAX_RECV as u64).contains(&max_recv) {
                    return self.protocol(sid, "Hello max_recv out of range");
                }
                if self.sessions.values().any(|o| o.open && o.nonce == nonce) {
                    self.closing.push((sid, CloseReason::SelfConnection));
                    return;
                }
                let s = self.sessions.get_mut(&sid).unwrap();
                s.peer = Some(Peer {
                    max_recv: max_recv as usize,
                    manifest,
                });
                if let Some((id, sequence)) = manifest {
                    self.push_info(Event::PeerManifest {
                        session: sid,
                        id,
                        sequence,
                    });
                }
            }
            Msg::Advertise { id, sequence } => {
                let p = s.peer.as_mut().unwrap();
                if p.manifest.is_none_or(|(_, q)| sequence > q) {
                    p.manifest = Some((id, sequence));
                    self.push_info(Event::PeerManifest {
                        session: sid,
                        id,
                        sequence,
                    });
                }
            }
            Msg::HaveSnapshot {
                digest,
                nchunks,
                body,
            } => self.on_snapshot(sid, digest, nchunks, body),
            Msg::HaveDelta { digest, set, clear } => self.on_delta(sid, digest, set, clear),
            Msg::HaveRequest { digest } => {
                if self.digests.contains_key(&digest) {
                    s.out.entry(digest).or_default().force = true;
                    s.dirty.insert(digest);
                } else {
                    self.push_control(
                        sid,
                        Msg::HaveSnapshot {
                            digest,
                            nchunks: 0,
                            body: Snapshot::List(Vec::new()),
                        },
                    );
                }
            }
            Msg::Request { req, root } => {
                if req <= s.highest_seen {
                    return self.protocol(sid, "request id did not increase");
                }
                s.highest_seen = req;
                let root = ChunkId(root);
                let reason = if !self.locate.contains_key(&root) {
                    Some(wire::R_UNKNOWN_CHUNK)
                } else if !self.held.contains(&root) {
                    Some(wire::R_NOT_HELD)
                } else if s.queue.len() >= self.cfg.upload_queue {
                    Some(wire::R_BUSY)
                } else {
                    None
                };
                match reason {
                    Some(reason) => self.push_control(sid, Msg::Reject { req, reason }),
                    None => s.queue.push_back(Up {
                        req,
                        kind: UpKind::Chunk(root),
                        offset: 0,
                        queued_at: now,
                    }),
                }
            }
            Msg::ManifestRequest { req, id } => {
                if req <= s.highest_seen {
                    return self.protocol(sid, "request id did not increase");
                }
                s.highest_seen = req;
                if !self.manifests.contains_key(&id) {
                    self.push_control(
                        sid,
                        Msg::Reject {
                            req,
                            reason: wire::R_MANIFEST_NOT_HELD,
                        },
                    );
                } else if s.queue.len() >= self.cfg.upload_queue {
                    self.push_control(
                        sid,
                        Msg::Reject {
                            req,
                            reason: wire::R_BUSY,
                        },
                    );
                } else {
                    s.queue.push_back(Up {
                        req,
                        kind: UpKind::Manifest(id),
                        offset: 0,
                        queued_at: now,
                    });
                }
            }
            Msg::Cancel { req } => {
                if req > s.highest_seen {
                    return self.protocol(sid, "Cancel for an unseen request");
                }
                if s.active.as_ref().is_some_and(|a| a.up.req == req) {
                    let a = s.active.take().unwrap();
                    self.release_upload(&a);
                } else {
                    s.queue.retain(|u| u.req != req);
                }
            }
            Msg::Reject { req, reason } => {
                if req >= s.next_req {
                    return self.protocol(sid, "reply to an unallocated request");
                }
                match s.downloads.get(&req).map(|d| d.kind) {
                    None => {}
                    Some(DlKind::Manifest { .. }) => {
                        self.manifest_done(sid, req, Err(ManifestFailure::Rejected), false)
                    }
                    Some(DlKind::Chunk { root, .. }) => {
                        self.on_chunk_reject(sid, req, root, reason, now)
                    }
                }
            }
            Msg::Data {
                req,
                offset,
                total,
                bytes,
            } => self.on_data(sid, req, offset, total, bytes, false, now),
            Msg::ManifestData {
                req,
                offset,
                total,
                bytes,
            } => self.on_data(sid, req, offset, total, bytes, true, now),
        }
    }

    fn on_snapshot(&mut self, sid: SessionId, d: Digest, nchunks: u64, body: Snapshot) {
        let Some(seg) = self.digests.get(&d) else {
            return;
        };
        let n = seg.chunks.len();
        let nbytes = n.div_ceil(8);
        let bits = match body {
            Snapshot::List(ix) if ix.is_empty() => vec![0; nbytes],
            _ if nchunks != n as u64 => {
                return self.protocol(sid, "snapshot does not match the segment")
            }
            Snapshot::List(ix) => {
                if ix.iter().any(|&i| i >= n as u64) {
                    return self.protocol(sid, "snapshot index past the segment");
                }
                let mut b = vec![0; nbytes];
                for i in ix {
                    set_bit(&mut b, i as usize, true);
                }
                b
            }
            Snapshot::Bitmap(b) => {
                if b.len() != nbytes {
                    return self.protocol(sid, "bitmap length does not match the segment");
                }
                if n % 8 != 0 && b[nbytes - 1] >> (n % 8) != 0 {
                    return self.protocol(sid, "bitmap padding bits set");
                }
                b
            }
        };
        let r = self
            .sessions
            .get_mut(&sid)
            .unwrap()
            .remote
            .entry(d)
            .or_default();
        r.bits = Some(bits);
        r.outstanding = false;
    }

    fn on_delta(&mut self, sid: SessionId, d: Digest, set: Vec<u64>, clear: Vec<u64>) {
        let Some(seg) = self.digests.get(&d) else {
            return;
        };
        let n = seg.chunks.len() as u64;
        let s = self.sessions.get_mut(&sid).unwrap();
        let r = s.remote.entry(d).or_default();
        if r.outstanding {
            return;
        }
        if r.bits.is_none() {
            return self.protocol(sid, "delta without a completed snapshot");
        }
        if set.iter().chain(&clear).any(|&i| i >= n) {
            return self.protocol(sid, "delta index past the segment");
        }
        let cs: BTreeSet<u64> = clear.iter().copied().collect();
        if set.iter().any(|i| cs.contains(i)) {
            return self.protocol(sid, "delta sets and clears the same index");
        }
        let b = r.bits.as_mut().unwrap();
        for i in set {
            set_bit(b, i as usize, true);
        }
        for i in clear {
            set_bit(b, i as usize, false);
        }
    }

    fn on_chunk_reject(&mut self, sid: SessionId, req: u64, root: ChunkId, reason: u8, now: u64) {
        let until = match reason {
            wire::R_BUSY => now.saturating_add(self.cfg.retry_backoff_ms),
            wire::R_NOT_HELD => {
                let locs = self.locate.get(&root).cloned().unwrap_or_default();
                let s = self.sessions.get_mut(&sid).unwrap();
                for (d, i) in locs {
                    if let Some(b) = s.remote.get_mut(&d).and_then(|r| r.bits.as_mut()) {
                        set_bit(b, i as usize, false);
                    }
                }
                u64::MAX
            }
            _ => u64::MAX,
        };
        if let Some(w) = self.wants.get_mut(&root) {
            w.excluded.insert(sid, until);
        }
        self.end_chunk_download(sid, req, false);
    }

    /// End a chunk download: free its reservation and the want's in-flight mark.
    fn end_chunk_download(&mut self, sid: SessionId, req: u64, cancel: bool) {
        let Some(dl) = self
            .sessions
            .get_mut(&sid)
            .and_then(|s| s.downloads.remove(&req))
        else {
            return;
        };
        let DlKind::Chunk {
            root, chunk_size, ..
        } = dl.kind
        else {
            unreachable!()
        };
        self.reserved_down -= chunk_size as u64;
        if let Some(w) = self.wants.get_mut(&root) {
            if w.inflight == Some((sid, req)) {
                w.inflight = None;
            }
        }
        if cancel {
            self.push_control(sid, Msg::Cancel { req });
        }
        self.reschedule = true;
    }

    #[allow(clippy::too_many_arguments)]
    fn on_data(
        &mut self,
        sid: SessionId,
        req: u64,
        offset: u64,
        total: u64,
        bytes: Vec<u8>,
        manifest: bool,
        now: u64,
    ) {
        let len = bytes.len() as u64;
        let s = self.sessions.get_mut(&sid).unwrap();
        if manifest {
            s.stats.manifest_down += len;
            self.totals.manifest_down += len;
        } else {
            s.stats.down += len;
            self.totals.down += len;
        }
        if req >= s.next_req {
            return self.protocol(sid, "reply to an unallocated request");
        }
        let kind = s.downloads.get(&req).map(|d| d.kind);
        let right_kind = match kind {
            Some(DlKind::Chunk { .. }) => !manifest,
            Some(DlKind::Manifest { .. }) => manifest,
            None => false,
        };
        if !right_kind {
            self.waste(sid, len, manifest);
            return;
        }
        let max_manifest = self.cfg.max_manifest_bytes;
        let dl = s.downloads.get_mut(&req).unwrap();
        // Total binding.
        let expected = match dl.kind {
            DlKind::Chunk { chunk_size, .. } => Some(chunk_size as u64),
            DlKind::Manifest { .. } => dl.total,
        };
        if let Some(t) = expected {
            if t != total {
                self.waste(sid, len, manifest);
                self.corrupt(sid, req, now);
                return;
            }
        } else if total > max_manifest {
            self.waste(sid, len, manifest);
            self.manifest_done(sid, req, Err(ManifestFailure::TooLarge), true);
            return;
        }
        if offset != dl.buf.len() as u64 {
            return self.protocol(sid, "fragment not contiguous");
        }
        if offset + len > total {
            return self.protocol(sid, "fragment past the total");
        }
        dl.total = Some(total);
        dl.buf.extend_from_slice(&bytes);
        dl.last_progress = now;
        if (dl.buf.len() as u64) < total {
            return;
        }
        match dl.kind {
            DlKind::Manifest { id } => {
                let buf = s
                    .downloads
                    .get_mut(&req)
                    .map(|d| std::mem::take(&mut d.buf))
                    .unwrap();
                let got: [u8; 32] = Sha256::digest(&buf).into();
                if got == id {
                    self.manifest_done(sid, req, Ok(buf), false);
                } else {
                    self.waste(sid, total, true);
                    self.manifest_done(sid, req, Err(ManifestFailure::WrongId), false);
                    self.strike(sid);
                }
            }
            DlKind::Chunk {
                root,
                sha1,
                chunk_size,
            } => {
                let dl = s.downloads.get_mut(&req).unwrap();
                let buf = std::mem::take(&mut dl.buf);
                let sent_at = dl.sent_at;
                let r = ChunkRef { root, sha1 };
                if verify_chunk(&r, chunk_size, &buf).is_err() {
                    self.waste(sid, total, false);
                    return self.corrupt(sid, req, now);
                }
                self.end_chunk_download(sid, req, false);
                match self.store.put(&r, buf) {
                    Err(_) => {
                        if let Some(w) = self.wants.get_mut(&root) {
                            if !w.pending_store_failed {
                                w.pending_store_failed = true;
                                self.critical.push_back(Event::StoreFailed { root });
                            }
                        }
                    }
                    Ok(()) => {
                        let s = self.sessions.get_mut(&sid).unwrap();
                        let cs = chunk_size as u64;
                        s.stats.verified_down += cs;
                        s.stats.chunks_down += 1;
                        self.totals.verified_down += cs;
                        self.totals.chunks_down += 1;
                        let sample = cs * 1024 / now.saturating_sub(sent_at).max(1);
                        s.rate = Some(s.rate.map_or(sample, |r| (3 * r + sample) / 4));
                        if self.held.insert(root) {
                            self.touch(&root);
                        }
                        self.push_info(Event::ChunkStored {
                            root,
                            from: Some(sid),
                        });
                        self.satisfied(root);
                    }
                }
            }
        }
    }

    fn waste(&mut self, sid: SessionId, n: u64, manifest: bool) {
        let s = self.sessions.get_mut(&sid).unwrap();
        if manifest {
            s.stats.manifest_wasted += n;
            self.totals.manifest_wasted += n;
        } else {
            s.stats.wasted += n;
            self.totals.wasted += n;
        }
    }

    /// The request ends as corrupt: event, strike, exclusion for the want.
    fn corrupt(&mut self, sid: SessionId, req: u64, _now: u64) {
        let s = self.sessions.get_mut(&sid).unwrap();
        match s.downloads.get(&req).map(|d| d.kind) {
            Some(DlKind::Chunk { root, .. }) => {
                s.stats.corrupt += 1;
                self.totals.corrupt += 1;
                if let Some(w) = self.wants.get_mut(&root) {
                    w.excluded.insert(sid, u64::MAX);
                }
                self.end_chunk_download(sid, req, true);
                self.push_info(Event::ChunkCorrupt { session: sid, root });
            }
            Some(DlKind::Manifest { .. }) => {
                self.manifest_done(sid, req, Err(ManifestFailure::Corrupt), true)
            }
            None => return,
        }
        self.strike(sid);
    }

    fn strike(&mut self, sid: SessionId) {
        let s = self.sessions.get_mut(&sid).unwrap();
        s.corrupt_strikes += 1;
        if s.corrupt_strikes >= self.cfg.max_corrupt {
            self.closing.push((sid, CloseReason::Misbehaving));
        }
    }

    // ------------------------------------------------------------- outbound

    /// Sessions that have a message ready for `poll_transmit`.
    pub fn sessions_with_output(&self) -> Vec<SessionId> {
        self.sessions
            .iter()
            .filter(|(sid, s)| {
                s.open
                    && (!s.hello_sent
                        || !s.control.is_empty()
                        || !s.dirty.is_empty()
                        || (s.active.is_some() && self.rate_ok())
                        || (s.active.is_none()
                            && !s.queue.is_empty()
                            && self.admissible(**sid, self.last_now)))
            })
            .map(|(k, _)| *k)
            .collect()
    }

    /// Next message for a session whose transport can take one message of up
    /// to `send_limit(sid)` bytes. A returned message counts as sent.
    pub fn poll_transmit(&mut self, sid: SessionId, now: u64) -> Option<Vec<u8>> {
        self.last_now = now;
        let s = self.sessions.get_mut(&sid).filter(|s| s.open)?;
        s.last_polled = now;
        let out = if !s.hello_sent {
            s.hello_sent = true;
            let manifest = self
                .manifests
                .iter()
                .map(|(id, r)| (*id, r.sequence))
                .max_by_key(|&(id, q)| (q, id));
            let s = self.sessions.get_mut(&sid).unwrap();
            s.advertised_seq = manifest.map(|m| m.1);
            Some(
                Msg::Hello {
                    version: wire::VERSION,
                    max_recv: s.max_recv as u64,
                    nonce: s.nonce,
                    manifest,
                }
                .encode(),
            )
        } else if let Some(m) = s.control.pop_front() {
            s.control_bytes -= m.len();
            Some(m)
        } else if let Some(m) = self.next_avail(sid) {
            Some(m)
        } else {
            self.next_upload(sid, now)
        };
        if let Some(m) = &out {
            let payload = match m[0] {
                wire::T_DATA | wire::T_MANIFEST_DATA => 0, // counted in next_upload
                _ => m.len() as u64,
            };
            let s = self.sessions.get_mut(&sid).unwrap();
            s.stats.wire_up += payload;
            self.totals.wire_up += payload;
        }
        self.reap(now);
        out
    }

    fn cur_bits(&self, d: &Digest) -> Vec<u8> {
        let seg = &self.digests[d];
        let mut b = vec![0; seg.chunks.len().div_ceil(8)];
        for (i, c) in seg.chunks.iter().enumerate() {
            if self.held.contains(&c.root) {
                set_bit(&mut b, i, true);
            }
        }
        b
    }

    fn next_avail(&mut self, sid: SessionId) -> Option<Vec<u8>> {
        let limit = self.send_limit(sid)?;
        loop {
            let d = *self.sessions[&sid].dirty.first()?;
            let Some(seg) = self.digests.get(&d) else {
                self.sessions.get_mut(&sid).unwrap().dirty.remove(&d);
                continue;
            };
            let n = seg.chunks.len();
            let nbytes = n.div_ceil(8);
            let cur = self.cur_bits(&d);
            let s = self.sessions.get_mut(&sid).unwrap();
            let o = s.out.entry(d).or_default();
            let any = cur.iter().any(|&b| b != 0);
            if o.force || (o.announced.is_none() && any) {
                o.force = false;
                let ix: Vec<u64> = (0..n).filter(|&i| bit(&cur, i)).map(|i| i as u64).collect();
                let body = if wire::list_len(&ix) < nbytes {
                    Snapshot::List(ix)
                } else {
                    Snapshot::Bitmap(cur.clone())
                };
                o.announced = Some(cur);
                return Some(
                    Msg::HaveSnapshot {
                        digest: d,
                        nchunks: n as u64,
                        body,
                    }
                    .encode(),
                );
            }
            if let Some(a) = &o.announced {
                if *a != cur {
                    let set: Vec<u64> = (0..n)
                        .filter(|&i| bit(&cur, i) && !bit(a, i))
                        .map(|i| i as u64)
                        .collect();
                    let clear: Vec<u64> = (0..n)
                        .filter(|&i| !bit(&cur, i) && bit(a, i))
                        .map(|i| i as u64)
                        .collect();
                    if 1 + 32 + wire::list_len(&set) + wire::list_len(&clear) <= limit {
                        o.announced = Some(cur);
                        return Some(
                            Msg::HaveDelta {
                                digest: d,
                                set,
                                clear,
                            }
                            .encode(),
                        );
                    }
                    o.force = true;
                    continue;
                }
            }
            s.dirty.remove(&d);
        }
    }

    fn rate_ok(&self) -> bool {
        self.cfg.upload_rate.is_none() || self.tokens > 0
    }

    fn refill(&mut self, now: u64) {
        if let Some(rate) = self.cfg.upload_rate {
            let cap = rate.max(wire::MAX_RECV as u64);
            let dt = now.saturating_sub(self.tokens_at);
            self.tokens = (self.tokens + rate.saturating_mul(dt) / 1000).min(cap);
            self.tokens_at = now;
        }
    }

    fn head_cost(&self, up: &Up) -> u64 {
        match up.kind {
            UpKind::Chunk(root) => self.chunk_info(&root).map_or(0, |(_, cs)| cs as u64),
            UpKind::Manifest(id) => self.manifests.get(&id).map_or(0, |r| r.bytes.len() as u64),
        }
    }

    fn fits(&self, up: &Up) -> bool {
        match up.kind {
            UpKind::Chunk(_) => self.reserved_up + self.head_cost(up) <= self.cfg.upload_budget,
            UpKind::Manifest(_) => self.manifest_uploads < self.cfg.manifest_uploads,
        }
    }

    /// Does session `a` rank above session `b` for the next upload slot?
    fn ranks_above(&self, a: SessionId, b: SessionId, now: u64) -> bool {
        let (sa, sb) = (&self.sessions[&a], &self.sessions[&b]);
        let (ha, hb) = (sa.queue.front().unwrap(), sb.queue.front().unwrap());
        let aged = |h: &Up| now.saturating_sub(h.queued_at) > self.cfg.upload_aging_ms;
        let rr = |x: SessionId| x.wrapping_sub(self.rr_last).wrapping_sub(1);
        match (aged(ha), aged(hb)) {
            (true, false) => return true,
            (false, true) => return false,
            (true, true) => {
                if ha.queued_at != hb.queued_at {
                    return ha.queued_at < hb.queued_at;
                }
            }
            (false, false) => {
                let (ca, cb) = (self.head_cost(ha) as u128, self.head_cost(hb) as u128);
                let na = (sa.stats.verified_down as u128 + ca) * (sb.stats.up as u128 + cb);
                let nb = (sb.stats.verified_down as u128 + cb) * (sa.stats.up as u128 + ca);
                if na != nb {
                    return na > nb;
                }
            }
        }
        rr(a) < rr(b)
    }

    /// May `sid` start its head upload now? Resources fit and no recently
    /// polled contender ranks above it.
    fn admissible(&self, sid: SessionId, now: u64) -> bool {
        let s = &self.sessions[&sid];
        let Some(h) = s.queue.front() else {
            return false;
        };
        if !self.fits(h) {
            return false;
        }
        !self.sessions.iter().any(|(&o, os)| {
            o != sid
                && os.open
                && os.active.is_none()
                && os.queue.front().is_some_and(|oh| self.fits(oh))
                && now.saturating_sub(os.last_polled) < self.cfg.upload_stall_ms
                && self.ranks_above(o, sid, now)
        })
    }

    fn release_upload(&mut self, a: &Active) {
        match a.up.kind {
            UpKind::Chunk(_) => self.reserved_up -= a.reserved,
            UpKind::Manifest(_) => self.manifest_uploads -= 1,
        }
        self.reschedule = true;
    }

    fn next_upload(&mut self, sid: SessionId, now: u64) -> Option<Vec<u8>> {
        let limit = self.send_limit(sid)?;
        if self.sessions[&sid].active.is_none() {
            let head = *self.sessions[&sid].queue.front()?;
            if let UpKind::Chunk(root) = head.kind {
                let ok = self.locate.contains_key(&root) && self.held.contains(&root);
                let bytes = if ok {
                    self.store.chunk(&root).ok()
                } else {
                    None
                };
                let Some(bytes) = bytes else {
                    self.sessions.get_mut(&sid).unwrap().queue.pop_front();
                    let reason = if self.locate.contains_key(&root) {
                        wire::R_NOT_HELD
                    } else {
                        wire::R_UNKNOWN_CHUNK
                    };
                    if reason == wire::R_NOT_HELD && self.held.remove(&root) {
                        self.touch(&root);
                    }
                    let m = Msg::Reject {
                        req: head.req,
                        reason,
                    }
                    .encode();
                    let s = self.sessions.get_mut(&sid).unwrap();
                    s.stats.wire_up += m.len() as u64;
                    self.totals.wire_up += m.len() as u64;
                    // Counted here because the caller only counts control/avail.
                    s.stats.wire_up -= m.len() as u64;
                    self.totals.wire_up -= m.len() as u64;
                    return Some(m);
                };
                if !self.admissible(sid, now) {
                    return None;
                }
                let cost = self.head_cost(&head);
                self.reserved_up += cost;
                let s = self.sessions.get_mut(&sid).unwrap();
                s.queue.pop_front();
                s.active = Some(Active {
                    up: head,
                    bytes,
                    reserved: cost,
                });
            } else {
                let UpKind::Manifest(id) = head.kind else {
                    unreachable!()
                };
                let Some(bytes) = self.manifests.get(&id).map(|r| r.bytes.clone()) else {
                    self.sessions.get_mut(&sid).unwrap().queue.pop_front();
                    return Some(
                        Msg::Reject {
                            req: head.req,
                            reason: wire::R_MANIFEST_NOT_HELD,
                        }
                        .encode(),
                    );
                };
                if !self.admissible(sid, now) {
                    return None;
                }
                self.manifest_uploads += 1;
                let s = self.sessions.get_mut(&sid).unwrap();
                s.queue.pop_front();
                s.active = Some(Active {
                    up: head,
                    bytes,
                    reserved: 0,
                });
            }
        }
        self.refill(now);
        let max = (limit - wire::DATA_OVERHEAD) as u64;
        let a = self.sessions[&sid].active.as_ref().unwrap();
        let total = a.bytes.len() as u64;
        let n = max.min(total - a.up.offset);
        if self.cfg.upload_rate.is_some() {
            if self.tokens < n {
                return None;
            }
            self.tokens -= n;
        }
        let s = self.sessions.get_mut(&sid).unwrap();
        let a = s.active.as_mut().unwrap();
        let off = a.up.offset;
        let bytes = a.bytes[off as usize..(off + n) as usize].to_vec();
        a.up.offset += n;
        let done = a.up.offset == total;
        let (msg, manifest) = match a.up.kind {
            UpKind::Chunk(_) => (
                Msg::Data {
                    req: a.up.req,
                    offset: off,
                    total,
                    bytes,
                },
                false,
            ),
            UpKind::Manifest(_) => (
                Msg::ManifestData {
                    req: a.up.req,
                    offset: off,
                    total,
                    bytes,
                },
                true,
            ),
        };
        let m = msg.encode();
        let hdr = m.len() as u64 - n;
        s.stats.wire_up += hdr;
        self.totals.wire_up += hdr;
        if manifest {
            s.stats.manifest_up += n;
            self.totals.manifest_up += n;
        } else {
            s.stats.up += n;
            self.totals.up += n;
        }
        if done {
            let a = s.active.take().unwrap();
            if !manifest {
                s.stats.chunks_up += 1;
                self.totals.chunks_up += 1;
            }
            self.release_upload(&a);
            self.rr_last = sid;
        }
        Some(m)
    }

    // -------------------------------------------------------------- timers

    /// Earliest time `handle_timeout` should be called.
    pub fn poll_timeout(&self) -> Option<u64> {
        let mut t: Option<u64> = None;
        let mut at = |x: u64| t = Some(t.map_or(x, |y| y.min(x)));
        if self.reschedule {
            at(self.last_now);
        }
        let c = &self.cfg;
        for s in self.sessions.values().filter(|s| s.open) {
            for dl in s.downloads.values() {
                at(dl
                    .last_progress
                    .saturating_add(c.progress_timeout_ms)
                    .min(dl.sent_at.saturating_add(c.request_lifetime_ms)));
            }
            if s.active.is_some() {
                at(s.last_polled.saturating_add(c.upload_stall_ms));
            }
        }
        for w in self.wants.values().filter(|w| w.wanted) {
            if w.prio == Priority::Urgent && !w.raised {
                at(w.episode_start.saturating_add(c.urgent_budget_ms));
                if let Some(x) = w.no_eligible_since {
                    at(x.saturating_add(c.unavailable_after_ms));
                }
            }
            if w.inflight.is_none() {
                for &u in w.excluded.values() {
                    if u != u64::MAX && u > self.last_now {
                        at(u);
                    }
                }
            }
        }
        if let Some(rate) = c.upload_rate {
            if self.tokens == 0 && self.sessions.values().any(|s| s.active.is_some()) && rate > 0 {
                at(self.tokens_at + 1000 * (wire::MAX_RECV as u64).div_ceil(rate).max(1));
            }
        }
        t
    }

    pub fn handle_timeout(&mut self, now: u64) {
        self.last_now = now;
        let c = self.cfg.clone();
        let mut expired = Vec::new();
        let mut stalled = Vec::new();
        for (&sid, s) in self.sessions.iter().filter(|(_, s)| s.open) {
            for (&req, dl) in &s.downloads {
                if now.saturating_sub(dl.last_progress) >= c.progress_timeout_ms
                    || now.saturating_sub(dl.sent_at) >= c.request_lifetime_ms
                {
                    expired.push((sid, req, dl.kind));
                }
            }
            if s.active.is_some() && now.saturating_sub(s.last_polled) >= c.upload_stall_ms {
                stalled.push(sid);
            }
        }
        for (sid, req, kind) in expired {
            let s = self.sessions.get_mut(&sid).unwrap();
            s.stats.timeouts += 1;
            self.totals.timeouts += 1;
            match kind {
                DlKind::Chunk { root, .. } => {
                    if let Some(w) = self.wants.get_mut(&root) {
                        w.excluded
                            .insert(sid, now.saturating_add(c.retry_backoff_ms));
                    }
                    self.end_chunk_download(sid, req, true);
                }
                DlKind::Manifest { .. } => {
                    self.manifest_done(sid, req, Err(ManifestFailure::Timeout), true)
                }
            }
        }
        for sid in stalled {
            let s = self.sessions.get_mut(&sid).unwrap();
            let mut a = s.active.take().unwrap();
            a.up.queued_at = now;
            s.queue.push_back(a.up);
            self.release_upload(&a);
        }
        self.refill(now);
        self.schedule(now);
        self.reap(now);
    }

    // ------------------------------------------------------------ scheduler

    fn advertises(&self, s: &Session, root: &ChunkId) -> bool {
        self.locate.get(root).is_some_and(|locs| {
            locs.iter().any(|(d, i)| {
                s.remote
                    .get(d)
                    .and_then(|r| r.bits.as_ref())
                    .is_some_and(|b| bit(b, *i as usize))
            })
        })
    }

    fn schedule(&mut self, now: u64) {
        self.reschedule = false;
        let open: Vec<SessionId> = self
            .sessions
            .iter()
            .filter(|(_, s)| s.open && s.peer.is_some())
            .map(|(k, _)| *k)
            .collect();
        // Median measured rate stands in for unmeasured sessions.
        let mut rates: Vec<u64> = open.iter().filter_map(|k| self.sessions[k].rate).collect();
        rates.sort_unstable();
        let default_rate = rates
            .get(rates.len() / 2)
            .copied()
            .unwrap_or(OPTIMISTIC_RATE);
        let mut cands: Vec<(Priority, usize, u64, ChunkId)> = Vec::new();
        for (root, w) in &self.wants {
            if !w.wanted || w.pending_store_failed || self.held.contains(root) {
                continue;
            }
            if w.inflight.is_some() {
                continue;
            }
            let rarity = open
                .iter()
                .filter(|k| self.advertises(&self.sessions[k], root))
                .count();
            let key_rarity = if w.prio == Priority::Urgent {
                0
            } else {
                rarity
            };
            cands.push((w.prio, key_rarity, w.tiebreak, *root));
        }
        cands.sort();
        for (_, _, _, root) in cands {
            let Some((r, cs)) = self.chunk_info(&root) else {
                self.mark_no_eligible(&root, now);
                continue;
            };
            let w = &self.wants[&root];
            let best = open
                .iter()
                .filter(|k| {
                    let s = &self.sessions[k];
                    s.open
                        && s.chunk_downloads() < self.cfg.per_session_inflight
                        && w.excluded.get(k).is_none_or(|&u| u <= now)
                        && self.advertises(s, &root)
                })
                .max_by_key(|k| {
                    let s = &self.sessions[k];
                    (s.rate.unwrap_or(default_rate), s.tiebreak)
                })
                .copied();
            let Some(sid) = best else {
                self.mark_no_eligible(&root, now);
                continue;
            };
            self.wants.get_mut(&root).unwrap().no_eligible_since = None;
            if self.reserved_down + cs as u64 > self.cfg.download_budget {
                continue;
            }
            let Some(req) = self.alloc_req(sid) else {
                continue;
            };
            self.reserved_down += cs as u64;
            let s = self.sessions.get_mut(&sid).unwrap();
            s.downloads.insert(
                req,
                Dl {
                    kind: DlKind::Chunk {
                        root,
                        sha1: r.sha1,
                        chunk_size: cs,
                    },
                    buf: Vec::new(),
                    total: None,
                    sent_at: now,
                    last_progress: now,
                },
            );
            let w = self.wants.get_mut(&root).unwrap();
            w.inflight = Some((sid, req));
            w.excluded.retain(|_, u| *u == u64::MAX || *u > now);
            self.push_control(sid, Msg::Request { req, root: root.0 });
        }
        // Urgent fallback.
        let mut raise = Vec::new();
        for (root, w) in self.wants.iter_mut() {
            if !w.wanted || w.prio != Priority::Urgent || w.raised {
                continue;
            }
            if w.inflight.is_some() {
                w.no_eligible_since = None;
            }
            let none = w
                .no_eligible_since
                .is_some_and(|t| now.saturating_sub(t) >= self.cfg.unavailable_after_ms);
            let late = now.saturating_sub(w.episode_start) >= self.cfg.urgent_budget_ms;
            if none || late {
                w.raised = true;
                if !w.pending_unavailable {
                    w.pending_unavailable = true;
                    raise.push(*root);
                }
            }
        }
        for root in raise {
            self.critical.push_back(Event::Unavailable { root });
        }
    }

    fn mark_no_eligible(&mut self, root: &ChunkId, now: u64) {
        if let Some(w) = self.wants.get_mut(root) {
            w.no_eligible_since.get_or_insert(now);
        }
    }
}
