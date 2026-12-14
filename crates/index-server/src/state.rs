//! Shared server state: the adopted manifest snapshot and the published
//! ranked reader, swapped together atomically as one [`Edition`].

use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{anyhow, Result};
use arc_swap::ArcSwap;
use bytes::Bytes;
use index_format::{
    ChunkId, ChunkSource, Index, Manifest, ManifestId, SignedManifest, VerifyingKey,
};

use crate::ranked::{Edition, RankedReader};
use crate::store::{self, ChunkFault, Pack};

/// One adopted manifest and everything needed to serve it. Immutable; a
/// request holds one `Arc<Snapshot>` for its whole life.
pub struct Snapshot {
    signed: Bytes,
    id: ManifestId,
    manifest: Manifest,
    packs: Arc<Packs>,
    index: Index<PackSource>,
}

/// Packs of a snapshot plus the chunk-root lookup table.
pub struct Packs {
    /// In manifest order (oldest segment first).
    packs: Vec<Arc<Pack>>,
    by_seq: HashMap<u64, usize>,
    /// First occurrence of each root: (pack position, chunk index).
    by_root: HashMap<ChunkId, (u32, u32)>,
    /// Chunk reads by the lookup `Index` (its cache misses).
    source_reads: AtomicU64,
}

impl Packs {
    fn open(data: &Path, m: &Manifest, prev: Option<&Packs>) -> Result<Packs> {
        let mut packs = Vec::with_capacity(m.segments.len());
        let mut by_seq = HashMap::new();
        let mut by_root = HashMap::new();
        for (pi, seg) in m.segments.iter().enumerate() {
            let reused = prev
                .and_then(|p| p.by_seq.get(&seg.seq).map(|&i| &p.packs[i]))
                .filter(|p| p.matches(seg, m.chunk_size))
                .cloned();
            let pack = match reused {
                Some(p) => p,
                None => Arc::new(Pack::open(data, seg, m.chunk_size)?),
            };
            by_seq.insert(seg.seq, pi);
            for (ci, r) in seg.chunks.iter().enumerate() {
                by_root.entry(r.root).or_insert((pi as u32, ci as u32));
            }
            packs.push(pack);
        }
        Ok(Packs {
            packs,
            by_seq,
            by_root,
            source_reads: AtomicU64::new(0),
        })
    }
}

/// The `ChunkSource` the lookup `Index` reads through.
///
/// `stable_chunk` returns the pack mmap. `chunk` still copies into an
/// `Arc<[u8]>` for a caller that does not use the stable view. The `Index`
/// verifies a stable view itself the first time in a snapshot.
#[derive(Clone)]
pub struct PackSource(Arc<Packs>);

impl ChunkSource for PackSource {
    fn chunk(&self, id: &ChunkId) -> index_format::Result<Arc<[u8]>> {
        take_budget()?;
        self.0.source_reads.fetch_add(1, Ordering::Relaxed);
        let &(p, c) = self
            .0
            .by_root
            .get(id)
            .ok_or(index_format::Error::MissingChunk(*id))?;
        Ok(Arc::from(&self.0.packs[p as usize].raw(c as usize)[..]))
    }

    /// Mmap view of `id`. Always `Some`, including `Some(Err)` for an unknown
    /// id or an exhausted search budget, so the caller does not fall through
    /// to [`chunk`](ChunkSource::chunk).
    ///
    /// This is `Pack::raw`, not `Pack::verified`: the `Index` checks the bytes
    /// itself. A pack rewritten in place after its first successful check is
    /// not detected by lookups until the next manifest adoption.
    fn stable_chunk(&self, id: &ChunkId) -> Option<index_format::Result<Bytes>> {
        if let Err(e) = take_budget() {
            return Some(Err(e));
        }
        self.0.source_reads.fetch_add(1, Ordering::Relaxed);
        let Some(&(p, c)) = self.0.by_root.get(id) else {
            return Some(Err(index_format::Error::MissingChunk(*id)));
        };
        Some(Ok(self.0.packs[p as usize].raw(c as usize)))
    }
}

/// A chunk located in the current snapshot.
#[derive(Clone)]
pub struct ChunkHandle {
    pack: Arc<Pack>,
    index: usize,
}

impl ChunkHandle {
    pub fn root(&self) -> ChunkId {
        self.pack
            .chunk_ref(self.index)
            .expect("index in range")
            .root
    }

    pub fn seq(&self) -> u64 {
        self.pack.seq()
    }

    pub fn index(&self) -> usize {
        self.index
    }

    pub fn is_verified(&self) -> bool {
        self.pack.is_verified(self.index)
    }

    /// Verified zero-copy bytes. Blocking on first use (hashes the chunk);
    /// free afterwards.
    pub fn verified_bytes(&self) -> Result<Bytes, ChunkFault> {
        self.pack.verified(self.index)
    }

    /// Hint the kernel to page the chunk in (non-blocking).
    pub fn will_need(&self) {
        self.pack.will_need(self.index)
    }
}

impl Snapshot {
    /// Open a snapshot over `data`, reusing packs from `prev` whose segment is unchanged.
    pub fn open(
        data: &Path,
        signed: SignedManifest,
        manifest: Manifest,
        prev: Option<&Snapshot>,
        lookup_cache_chunks: usize,
    ) -> Result<Snapshot> {
        let packs = Arc::new(Packs::open(data, &manifest, prev.map(|p| &*p.packs))?);
        let index = Index::open(manifest.clone(), PackSource(packs.clone()))
            .with_cache_capacity(lookup_cache_chunks);
        // Pre-load segment directories before publication so later lookups and
        // budgeted searches usually find them decoded. Cost per segment: the
        // directory, the hash blocks covering prefix 0..0, and every record whose
        // infohash shares that 8-byte prefix (materialized before the full 20-byte
        // compare; normally none). The first error stops the probe, so later
        // segments' directories stay lazy and their first load is charged to
        // whichever request needs it (500 on the HTTP lookup API, error 900 on /api).
        if let Err(e) = index.find_by_infohash(&[0u8; 20]) {
            tracing::warn!(error = %e, "directory pre-load failed; remaining directories load lazily");
        }
        let id = signed.id();
        Ok(Snapshot {
            signed: Bytes::from(signed.to_bytes()),
            id,
            manifest,
            packs,
            index,
        })
    }

    /// The exact signed manifest bytes.
    pub fn signed(&self) -> &Bytes {
        &self.signed
    }

    pub fn id(&self) -> &ManifestId {
        &self.id
    }

    pub fn id_hex(&self) -> String {
        hex(&self.id)
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn sequence(&self) -> u64 {
        self.manifest.sequence
    }

    /// Point lookups (`get`, `find_by_infohash`, `search_title`). Blocking:
    /// call from the blocking pool.
    pub fn index(&self) -> &Index<PackSource> {
        &self.index
    }

    pub fn chunk(&self, id: &ChunkId) -> Option<ChunkHandle> {
        let &(p, c) = self.packs.by_root.get(id)?;
        Some(ChunkHandle {
            pack: self.packs.packs[p as usize].clone(),
            index: c as usize,
        })
    }

    /// The chunk at torrent path `s{seq}/c{index}`.
    pub fn chunk_at(&self, seq: u64, index: usize) -> Option<ChunkHandle> {
        let &p = self.packs.by_seq.get(&seq)?;
        let pack = &self.packs.packs[p];
        (index < pack.chunk_count()).then(|| ChunkHandle {
            pack: pack.clone(),
            index,
        })
    }

    pub fn pack(&self, seq: u64) -> Option<Arc<Pack>> {
        self.packs
            .by_seq
            .get(&seq)
            .map(|&i| self.packs.packs[i].clone())
    }

    /// Chunk reads the lookup index has made from the packs (cache misses).
    pub fn source_reads(&self) -> u64 {
        self.packs.source_reads.load(Ordering::Relaxed)
    }

    /// Distinct chunk roots served.
    pub fn chunk_count(&self) -> usize {
        self.packs.by_root.len()
    }
}

/// Result of [`AppState::reload`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReloadOutcome {
    /// A newer manifest is now served.
    Adopted { sequence: u64 },
    /// `manifest.ixsm` is the one already served.
    Unchanged,
    /// The installed manifest was not adopted; the current one keeps serving.
    Refused(String),
}

struct Inner {
    data: PathBuf,
    key: VerifyingKey,
    lookup_cache_chunks: usize,
    /// The served edition: one snapshot and at most one ranked reader.
    current: ArcSwap<Edition>,
    /// Compose-and-store gate for `current`; never held during index work.
    edition_gate: Mutex<()>,
    reload_lock: Mutex<()>,
    torznab: crate::torznab::Runtime,
    tracker: crate::tracker::Runtime,
    index_torrent: crate::index_torrent::Runtime,
    mesh: crate::mesh::Runtime,
    ranked: crate::ranked::Runtime,
    library: crate::library::Runtime,
    forwarded_for_scope: crate::client_addr::ForwardedForScope,
}

/// Cheap-to-clone handle every protocol module shares.
#[derive(Clone)]
pub struct AppState(Arc<Inner>);

impl AppState {
    /// Load and verify `manifest.ixsm` and map every pack. Blocking.
    pub fn open(data: &Path, key: VerifyingKey, lookup_cache_chunks: usize) -> Result<AppState> {
        let mut cfg = crate::Config::new(data, key);
        cfg.lookup_cache_chunks = lookup_cache_chunks;
        Self::from_config(&cfg)
    }

    /// Open with every setting from `cfg` (protocol settings included). Blocking.
    pub fn from_config(cfg: &crate::Config) -> Result<AppState> {
        let (data, key, lookup_cache_chunks) = (
            cfg.data_dir.as_path(),
            cfg.publisher_key,
            cfg.lookup_cache_chunks,
        );
        let (signed, m) = store::read_manifest(data, &key)?;
        let snap = Snapshot::open(data, signed, m, None, lookup_cache_chunks)?;
        tracing::info!(sequence = snap.sequence(), manifest = %snap.id_hex(), segments = snap.manifest().segments.len(), "manifest adopted");
        let mesh = crate::mesh::Runtime::new(cfg.mesh.clone());
        mesh.note_manifest(*snap.id());
        let snap = Arc::new(snap);
        let ranked = crate::ranked::Runtime::new(cfg.search.clone(), data, snap.clone());
        let library = crate::library::Runtime::new(cfg.library.clone(), data, ranked.root())?;
        Ok(AppState(Arc::new(Inner {
            data: data.to_path_buf(),
            key,
            lookup_cache_chunks,
            current: ArcSwap::from_pointee(Edition {
                snapshot: snap,
                ranked: None,
                library: None,
            }),
            edition_gate: Mutex::new(()),
            reload_lock: Mutex::new(()),
            torznab: crate::torznab::Runtime::new(cfg.torznab.clone()),
            tracker: crate::tracker::Runtime::new(cfg.tracker.clone())?,
            index_torrent: crate::index_torrent::Runtime::new(cfg.index_torrent.clone()),
            mesh,
            ranked,
            library,
            forwarded_for_scope: cfg.forwarded_for_scope,
        })))
    }

    /// The snapshot to serve this request from (lock-free).
    pub fn current(&self) -> Arc<Snapshot> {
        self.0.current.load().snapshot.clone()
    }

    /// The snapshot and ranked reader to serve one search from (lock-free).
    /// Load it once per request and use only that pair.
    pub fn edition(&self) -> Arc<Edition> {
        self.0.current.load_full()
    }

    pub fn ranked(&self) -> &crate::ranked::Runtime {
        &self.0.ranked
    }

    /// Publish a ranked reader under the edition gate. Refused unless its
    /// sequence is greater than the published reader's and not greater than
    /// the served snapshot's. Publishing a reader of a different generation
    /// retires the previous reader's generation (deleted when its last user
    /// drops it).
    pub(crate) fn publish_ranked(&self, r: Arc<RankedReader>) -> bool {
        let _g = self
            .0
            .edition_gate
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let cur = self.0.current.load_full();
        if r.sequence() > cur.snapshot.sequence() {
            return false;
        }
        if let Some(old) = &cur.ranked {
            if r.sequence() <= old.sequence() {
                return false;
            }
            if !Arc::ptr_eq(old.generation(), r.generation()) {
                old.generation().retire();
            }
        }
        self.0.current.store(Arc::new(Edition {
            snapshot: cur.snapshot.clone(),
            ranked: Some(r),
            library: cur.library.clone().filter(|r| r.compatible(&cur.snapshot)),
        }));
        true
    }

    pub fn library(&self) -> &crate::library::Runtime {
        &self.0.library
    }

    pub(crate) fn publish_library(&self, r: Arc<crate::library::Reader>) -> bool {
        let _gate = self
            .0
            .edition_gate
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let cur = self.0.current.load_full();
        if r.acquire(&cur.snapshot).is_err() {
            return false;
        }
        self.0.current.store(Arc::new(Edition {
            snapshot: cur.snapshot.clone(),
            ranked: cur.ranked.clone(),
            library: Some(r),
        }));
        true
    }

    pub fn torznab(&self) -> &crate::torznab::Runtime {
        &self.0.torznab
    }

    pub fn tracker(&self) -> &crate::tracker::Runtime {
        &self.0.tracker
    }

    pub fn index_torrent(&self) -> &crate::index_torrent::Runtime {
        &self.0.index_torrent
    }

    pub fn mesh(&self) -> &crate::mesh::Runtime {
        &self.0.mesh
    }

    pub fn forwarded_for_scope(&self) -> crate::client_addr::ForwardedForScope {
        self.0.forwarded_for_scope
    }

    /// Track `infohash` without an index lookup. Idempotent. Not persisted.
    /// Survives reload. Fails when `max_extra` is full and the hash is new.
    pub fn register_tracked_infohash(
        &self,
        infohash: [u8; 20],
    ) -> Result<(), crate::tracker::ExtraCapFull> {
        self.0.tracker.register(infohash)
    }

    /// Drop an extra registration. The swarm, if any, is stale until the next
    /// announce re-checks it against the published snapshot.
    pub fn unregister_tracked_infohash(&self, infohash: &[u8; 20]) {
        self.0.tracker.unregister(infohash);
    }

    /// Bound UDP address, once the listener has started. `None` before bind.
    pub fn tracker_udp_addr(&self) -> Option<std::net::SocketAddr> {
        self.0.tracker.udp_addr()
    }

    pub fn data_dir(&self) -> &Path {
        &self.0.data
    }

    pub fn publisher_key(&self) -> &VerifyingKey {
        &self.0.key
    }

    /// Re-read `manifest.ixsm`; adopt it if it is newer, validly signed and
    /// all its packs are present. Blocking (file I/O, mmap, signature check).
    pub fn reload_blocking(&self) -> ReloadOutcome {
        let _g = self.0.reload_lock.lock().unwrap_or_else(|e| e.into_inner());
        let cur = self.current();
        let refused = |e: anyhow::Error| {
            let reason = format!("{e:#}");
            tracing::warn!(%reason, "manifest not adopted; still serving sequence {}", cur.sequence());
            ReloadOutcome::Refused(reason)
        };
        let (signed, m) = match store::read_manifest(&self.0.data, &self.0.key) {
            Ok(x) => x,
            Err(e) => return refused(e),
        };
        if signed.id() == *cur.id() {
            return ReloadOutcome::Unchanged;
        }
        if !m.is_newer_than(cur.manifest()) {
            return refused(anyhow!(
                "sequence {} is not newer than served {}",
                m.sequence,
                cur.sequence()
            ));
        }
        if m.chunk_size != cur.manifest().chunk_size {
            return refused(anyhow!(
                "chunk size {} differs from served {}; a new lineage needs a restart",
                m.chunk_size,
                cur.manifest().chunk_size
            ));
        }
        for seg in &m.segments {
            if let Some(old) = cur.manifest().segments.iter().find(|s| s.seq == seg.seq) {
                if old != seg {
                    return refused(anyhow!(
                        "segment {} has a different descriptor than the served one",
                        seg.seq
                    ));
                }
            }
        }
        match Snapshot::open(
            &self.0.data,
            signed,
            m,
            Some(&cur),
            self.0.lookup_cache_chunks,
        ) {
            Ok(snap) => {
                let sequence = snap.sequence();
                tracing::info!(sequence, manifest = %snap.id_hex(), "manifest adopted");
                // The gate keeps a publish of the previous snapshot from landing
                // after this store. poke is notify_one, only on adopt.
                // Mesh keeps the last eight adopted ids and does not drop members.
                self.0.mesh.note_manifest(*snap.id());
                let snap = Arc::new(snap);
                let _gate = self.0.index_torrent.publish_gate();
                {
                    // Adoption never waits on indexing: compose, store, notify.
                    let _eg = self
                        .0
                        .edition_gate
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    let ranked = self.0.current.load().ranked.clone();
                    self.0.current.store(Arc::new(Edition {
                        snapshot: snap.clone(),
                        ranked,
                        library: self
                            .0
                            .current
                            .load()
                            .library
                            .clone()
                            .filter(|r| r.compatible(&snap)),
                    }));
                }
                self.0.ranked.adopted(snap);
                self.0.index_torrent.poke();
                ReloadOutcome::Adopted { sequence }
            }
            Err(e) => refused(e),
        }
    }

    /// [`reload_blocking`](Self::reload_blocking) on the blocking pool.
    pub async fn reload(&self) -> ReloadOutcome {
        let s = self.clone();
        tokio::task::spawn_blocking(move || s.reload_blocking())
            .await
            .unwrap_or_else(|e| ReloadOutcome::Refused(format!("reload task failed: {e}")))
    }
}

thread_local! {
    /// Remaining chunk reads for the search running on this thread; `None` = unlimited.
    static BUDGET: Cell<Option<u32>> = const { Cell::new(None) };
    static EXHAUSTED: Cell<bool> = const { Cell::new(false) };
}

fn take_budget() -> index_format::Result<()> {
    BUDGET.with(|b| match b.get() {
        None => Ok(()),
        Some(0) => {
            EXHAUSTED.with(|e| e.set(true));
            Err(index_format::Error::Io(
                "search chunk budget exhausted".into(),
            ))
        }
        Some(n) => {
            b.set(Some(n - 1));
            Ok(())
        }
    })
}

/// Restores the thread's budget state on drop, including on unwind, so a
/// reused pool thread starts clean.
struct BudgetGuard {
    prev: Option<u32>,
    prev_exhausted: bool,
}

impl Drop for BudgetGuard {
    fn drop(&mut self) {
        BUDGET.with(|b| b.set(self.prev));
        EXHAUSTED.with(|e| e.set(self.prev_exhausted));
    }
}

/// Run `f` (blocking, on this thread) allowing at most `chunks` reads from
/// the packs by the lookup index (its cache misses; hits are not charged).
/// Returns `f`'s result and whether the budget ran out.
pub fn with_chunk_budget<R>(chunks: u32, f: impl FnOnce() -> R) -> (R, bool) {
    let _guard = BudgetGuard {
        prev: BUDGET.with(|b| b.replace(Some(chunks))),
        prev_exhausted: EXHAUSTED.with(|e| e.replace(false)),
    };
    let r = f();
    let exhausted = EXHAUSTED.with(|e| e.get());
    (r, exhausted)
}

pub(crate) fn hex(b: &[u8]) -> String {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(b.len() * 2);
    for &x in b {
        s.push(H[(x >> 4) as usize] as char);
        s.push(H[(x & 15) as usize] as char);
    }
    s
}

pub(crate) fn unhex<const N: usize>(s: &str) -> Option<[u8; N]> {
    if s.len() != 2 * N {
        return None;
    }
    let mut out = [0u8; N];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(s.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(out)
}
