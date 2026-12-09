//! Reading an index: lazy directories, verified chunk reads, newest-wins
//! visibility, streaming title intersection, and suffix compaction.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::chunk::{verify_chunk, ChunkId, ChunkSink, ChunkSource, VerifyingSource};
use crate::enc::Read;
use crate::error::{Error, Result};
use crate::manifest::Manifest;
use crate::record::{decode_entry, tokenize, Entry, Record};
use crate::segment::{build_stream, BuildConfig, Directory, SegmentDesc, CODEC_RAW, HASH_ENTRY};

const DEFAULT_CACHE_CHUNKS: usize = 64;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Bytes a fetch already checked, or a stable view of them.
#[derive(Clone, Debug)]
enum ChunkView {
    Owned(Arc<[u8]>),
    Stable(bytes::Bytes),
}

impl ChunkView {
    fn as_slice(&self) -> &[u8] {
        match self {
            ChunkView::Owned(b) => b,
            ChunkView::Stable(b) => b,
        }
    }
}

/// Bounded FIFO of checked views, plus the ids of stable chunks this index
/// has already checked. The id set is not cleared when a view is evicted.
struct ChunkCache {
    map: HashMap<ChunkId, ChunkView>,
    order: VecDeque<ChunkId>,
    verified: HashSet<ChunkId>,
}

impl ChunkCache {
    fn new() -> Self {
        ChunkCache {
            map: HashMap::new(),
            order: VecDeque::new(),
            verified: HashSet::new(),
        }
    }
}

/// A queryable index over a verified manifest and a chunk source. Every chunk
/// is checked against the manifest before any byte of it is trusted.
/// Directories load lazily, so a sparse source only needs the chunks a lookup
/// touches.
///
/// A source that returns [`ChunkSource::stable_chunk`] is checked once in this
/// index. Later reads of that id reuse the view and do not hash again. A pack
/// rewritten in place after its first successful check is not detected by
/// lookups until the next manifest adoption.
pub struct Index<S> {
    manifest: Manifest,
    src: VerifyingSource<S>,
    dirs: Mutex<Vec<Option<Arc<Directory>>>>,
    cache: Mutex<ChunkCache>,
    cache_cap: usize,
}

impl<S: ChunkSource> Index<S> {
    /// No I/O happens here. Pass a manifest obtained from `SignedManifest::verify`.
    pub fn open(manifest: Manifest, source: S) -> Self {
        let src = VerifyingSource::new(source, &manifest);
        let n = manifest.segments.len();
        Index {
            manifest,
            src,
            dirs: Mutex::new(vec![None; n]),
            cache: Mutex::new(ChunkCache::new()),
            cache_cap: DEFAULT_CACHE_CHUNKS,
        }
    }

    /// Verified chunks kept in memory (0 disables the cache).
    pub fn with_cache_capacity(mut self, chunks: usize) -> Self {
        self.cache_cap = chunks;
        self
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn source(&self) -> &S {
        self.src.inner()
    }

    fn cs(&self) -> u64 {
        self.manifest.chunk_size as u64
    }

    fn fetch(&self, seg: usize, ci: u64) -> Result<ChunkView> {
        let desc = &self.manifest.segments[seg];
        let r = desc
            .chunks
            .get(ci as usize)
            .ok_or(Error::Decode("offset beyond segment"))?;
        if let Some(b) = lock(&self.cache).map.get(&r.root).cloned() {
            return Ok(b);
        }
        // Ask the inner source. VerifyingSource::stable_chunk stays None, so
        // a wrapper cannot hand out a view this index has not checked.
        if let Some(got) = self.source().stable_chunk(&r.root) {
            let bytes = got?;
            let seen = lock(&self.cache).verified.contains(&r.root);
            if !seen {
                verify_chunk(r, self.manifest.chunk_size, bytes.as_ref())?;
            }
            let view = ChunkView::Stable(bytes);
            self.retain(r.root, view.clone(), true);
            return Ok(view);
        }
        let owned = self.src.chunk(&r.root)?;
        let view = ChunkView::Owned(owned);
        self.retain(r.root, view.clone(), false);
        Ok(view)
    }

    /// Remember a stable id only after `verified` is true. A failed check
    /// never reaches here. At capacity, drop the oldest view instead of
    /// clearing the cache. Push the id only when it was not already cached,
    /// so two racing inserts do not put it on the queue twice.
    fn retain(&self, id: ChunkId, view: ChunkView, verified: bool) {
        let mut c = lock(&self.cache);
        if verified {
            c.verified.insert(id);
        }
        if self.cache_cap == 0 {
            return;
        }
        if let Some(slot) = c.map.get_mut(&id) {
            *slot = view;
            return;
        }
        while c.map.len() >= self.cache_cap {
            let Some(old) = c.order.pop_front() else {
                break;
            };
            c.map.remove(&old);
        }
        c.map.insert(id, view);
        c.order.push_back(id);
    }

    fn reader(&self, seg: usize, off: u64, len: u64) -> Result<StreamReader<'_, S>> {
        let end = off
            .checked_add(len)
            .ok_or(Error::Decode("range overflows"))?;
        let desc = &self.manifest.segments[seg];
        if end > desc.stream_len {
            return Err(Error::Decode("range beyond stream"));
        }
        Ok(StreamReader {
            ix: self,
            seg,
            pos: off,
            end,
            cur: None,
        })
    }

    fn block(&self, seg: usize, off: u64, len: u64) -> Result<(StreamReader<'_, S>, u32)> {
        let mut r = self.reader(seg, off, len)?;
        let codec = r.u8()?;
        if codec != CODEC_RAW {
            return Err(Error::UnsupportedCodec(codec));
        }
        let count = r.u32le()?;
        if count as u64 > r.remaining() {
            return Err(Error::Decode("block count exceeds block"));
        }
        Ok((r, count))
    }

    fn dir(&self, seg: usize) -> Result<Arc<Directory>> {
        if let Some(d) = &lock(&self.dirs)[seg] {
            return Ok(d.clone());
        }
        let desc = &self.manifest.segments[seg];
        let bytes = self
            .reader(seg, desc.dir_offset, desc.dir_len)?
            .bytes(desc.dir_len)?;
        let d = Arc::new(Directory::decode(&bytes, desc)?);
        lock(&self.dirs)[seg] = Some(d.clone());
        Ok(d)
    }

    /// Entry for `id` in one segment, with its ordinal.
    fn find_in(&self, seg: usize, id: &str) -> Result<Option<(u32, Entry)>> {
        if !self.manifest.segments[seg].covers(id) {
            return Ok(None);
        }
        let d = self.dir(seg)?;
        let i = d
            .rec
            .partition_point(|f| f.first.as_bytes() <= id.as_bytes());
        if i == 0 {
            return Ok(None);
        }
        let f = &d.rec[i - 1];
        let (mut r, count) = self.block(seg, f.off, f.len)?;
        for k in 0..count {
            let e = decode_entry(&mut r)?;
            match e.identifier().as_bytes().cmp(id.as_bytes()) {
                std::cmp::Ordering::Equal => return Ok(Some((f.first_ord + k, e))),
                std::cmp::Ordering::Greater => return Ok(None),
                std::cmp::Ordering::Less => {}
            }
        }
        Ok(None)
    }

    fn entry_at(&self, seg: usize, ord: u32) -> Result<Entry> {
        let d = self.dir(seg)?;
        if ord >= d.record_count {
            return Err(Error::Decode("ordinal out of range"));
        }
        let f = &d.rec[d.rec.partition_point(|f| f.first_ord <= ord) - 1];
        let (mut r, count) = self.block(seg, f.off, f.len)?;
        let k = ord - f.first_ord;
        if k >= count {
            return Err(Error::Decode("ordinal not in its block"));
        }
        for _ in 0..k {
            decode_entry(&mut r)?;
        }
        decode_entry(&mut r)
    }

    /// True if a segment newer than `seg` holds an entry for `id`.
    fn shadowed(&self, seg: usize, id: &str) -> Result<bool> {
        for j in seg + 1..self.manifest.segments.len() {
            if self.find_in(j, id)?.is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Record by identifier: the newest segment holding it wins; a tombstone there means absent.
    pub fn get(&self, id: &str) -> Result<Option<Record>> {
        for seg in (0..self.manifest.segments.len()).rev() {
            if let Some((_, e)) = self.find_in(seg, id)? {
                return Ok(e.into_live());
            }
        }
        Ok(None)
    }

    /// Every visible record whose full infohash is `h`, ascending identifier.
    pub fn find_by_infohash(&self, h: &[u8; 20]) -> Result<Vec<Record>> {
        let mut prefix = [0u8; 8];
        prefix.copy_from_slice(&h[..8]);
        let mut out = Vec::new();
        for seg in 0..self.manifest.segments.len() {
            let d = self.dir(seg)?;
            let start = d
                .hash
                .partition_point(|f| f.first < prefix)
                .saturating_sub(1);
            let mut ords = Vec::new();
            'blocks: for f in &d.hash[start..] {
                if f.first > prefix {
                    break;
                }
                let (mut r, count) = self.block(seg, f.off, f.len)?;
                if count as u64 * HASH_ENTRY as u64 > r.remaining() {
                    return Err(Error::Decode("infohash block too short"));
                }
                for _ in 0..count {
                    let p = r.arr::<8>()?;
                    let ord = r.u32le()?;
                    if p == prefix {
                        ords.push(ord);
                    } else if p > prefix {
                        break 'blocks;
                    }
                }
            }
            for ord in ords {
                if let Entry::Live(rec) = self.entry_at(seg, ord)? {
                    if &rec.infohash == h && !self.shadowed(seg, &rec.identifier)? {
                        out.push(rec);
                    }
                }
            }
        }
        out.sort_by(|a, b| a.identifier.cmp(&b.identifier));
        Ok(out)
    }

    /// The first (lowest identifier) visible record with infohash `h`.
    pub fn get_by_infohash(&self, h: &[u8; 20]) -> Result<Option<Record>> {
        Ok(self.find_by_infohash(h)?.into_iter().next())
    }

    fn postings(&self, seg: usize, term: &str) -> Result<Option<Postings<'_, S>>> {
        let d = self.dir(seg)?;
        let i = d
            .term
            .partition_point(|f| f.first.as_bytes() <= term.as_bytes());
        if i == 0 {
            return Ok(None);
        }
        let f = &d.term[i - 1];
        let (mut r, count) = self.block(seg, f.off, f.len)?;
        for _ in 0..count {
            let t = r.str()?;
            let n = r.v()?;
            if n == 0 || n > r.remaining() {
                return Err(Error::Decode("bad posting count"));
            }
            match t.as_bytes().cmp(term.as_bytes()) {
                std::cmp::Ordering::Equal => {
                    return Ok(Some(Postings {
                        r,
                        left: n,
                        cur: None,
                        limit: d.record_count,
                    }))
                }
                std::cmp::Ordering::Greater => return Ok(None),
                std::cmp::Ordering::Less => {
                    for _ in 0..n {
                        r.v()?;
                    }
                }
            }
        }
        Ok(None)
    }

    /// Visible records whose title tokens include every query token, ascending
    /// identifier, at most `limit`. A query with no tokens returns nothing.
    pub fn search_title(&self, query: &str, limit: usize) -> Result<Vec<Record>> {
        let terms = tokenize(query);
        if terms.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let mut streams = Vec::new();
        for seg in 0..self.manifest.segments.len() {
            let mut lists = Vec::with_capacity(terms.len());
            for t in &terms {
                match self.postings(seg, t)? {
                    Some(p) => lists.push(p),
                    None => {
                        lists.clear();
                        break;
                    }
                }
            }
            if !lists.is_empty() {
                let mut s = SegMatches {
                    ix: self,
                    seg,
                    lists,
                    heads: Vec::new(),
                    started: false,
                    done: false,
                };
                let head = s.next()?;
                streams.push((s, head));
            }
        }
        let mut out = Vec::new();
        while out.len() < limit {
            let mut best: Option<usize> = None;
            for (i, (_, h)) in streams.iter().enumerate() {
                if let Some(r) = h {
                    if best.is_none_or(|b| r.identifier < streams[b].1.as_ref().unwrap().identifier)
                    {
                        best = Some(i);
                    }
                }
            }
            let Some(b) = best else { break };
            let next = streams[b].0.next()?;
            out.push(std::mem::replace(&mut streams[b].1, next).unwrap());
        }
        Ok(out)
    }
}

// ---------------------------------------------------------------- stream reader

struct StreamReader<'a, S> {
    ix: &'a Index<S>,
    seg: usize,
    pos: u64,
    end: u64,
    cur: Option<(u64, ChunkView)>,
}

impl<S: ChunkSource> StreamReader<'_, S> {
    fn chunk(&mut self) -> Result<(usize, ChunkView)> {
        let cs = self.ix.cs();
        let ci = self.pos / cs;
        let off = (self.pos % cs) as usize;
        match &self.cur {
            Some((c, b)) if *c == ci => Ok((off, b.clone())),
            _ => {
                let b = self.ix.fetch(self.seg, ci)?;
                self.cur = Some((ci, b.clone()));
                Ok((off, b))
            }
        }
    }
}

impl<S: ChunkSource> Read for StreamReader<'_, S> {
    fn u8(&mut self) -> Result<u8> {
        if self.pos >= self.end {
            return Err(Error::Decode("read past block end"));
        }
        let (off, b) = self.chunk()?;
        self.pos += 1;
        Ok(b.as_slice()[off])
    }

    fn remaining(&self) -> u64 {
        self.end - self.pos
    }

    fn read_into(&mut self, buf: &mut [u8]) -> Result<()> {
        if buf.len() as u64 > self.remaining() {
            return Err(Error::Decode("read past block end"));
        }
        let mut done = 0;
        while done < buf.len() {
            let (off, b) = self.chunk()?;
            let bytes = b.as_slice();
            let n = (bytes.len() - off).min(buf.len() - done);
            buf[done..done + n].copy_from_slice(&bytes[off..off + n]);
            done += n;
            self.pos += n as u64;
        }
        Ok(())
    }

    fn skip(&mut self, n: u64) -> Result<()> {
        if n > self.remaining() {
            return Err(Error::Decode("read past block end"));
        }
        self.pos += n;
        Ok(())
    }
}

// ---------------------------------------------------------------- postings

struct Postings<'a, S> {
    r: StreamReader<'a, S>,
    left: u64,
    cur: Option<u32>,
    limit: u32,
}

impl<S: ChunkSource> Postings<'_, S> {
    fn next(&mut self) -> Result<Option<u32>> {
        if self.left == 0 {
            return Ok(None);
        }
        let d = self.r.v()?;
        let o = match self.cur {
            None => d,
            Some(_) if d == 0 => return Err(Error::Decode("posting delta is zero")),
            Some(p) => (p as u64)
                .checked_add(d)
                .ok_or(Error::Decode("posting overflows"))?,
        };
        if o >= self.limit as u64 {
            return Err(Error::Decode("posting ordinal out of range"));
        }
        self.left -= 1;
        self.cur = Some(o as u32);
        Ok(self.cur)
    }
}

/// Streaming intersection of one segment's posting lists, filtered by visibility.
struct SegMatches<'a, S> {
    ix: &'a Index<S>,
    seg: usize,
    lists: Vec<Postings<'a, S>>,
    heads: Vec<u32>,
    started: bool,
    done: bool,
}

impl<S: ChunkSource> SegMatches<'_, S> {
    fn advance(&mut self, i: usize) -> Result<bool> {
        match self.lists[i].next()? {
            Some(o) => {
                self.heads[i] = o;
                Ok(true)
            }
            None => {
                self.done = true;
                Ok(false)
            }
        }
    }

    fn next_ord(&mut self) -> Result<Option<u32>> {
        if self.done {
            return Ok(None);
        }
        if !self.started {
            self.started = true;
            self.heads = vec![0; self.lists.len()];
            for i in 0..self.lists.len() {
                if !self.advance(i)? {
                    return Ok(None);
                }
            }
        } else {
            for i in 0..self.lists.len() {
                if !self.advance(i)? {
                    return Ok(None);
                }
            }
        }
        loop {
            let max = *self.heads.iter().max().unwrap();
            if self.heads.iter().all(|&h| h == max) {
                return Ok(Some(max));
            }
            for i in 0..self.lists.len() {
                while self.heads[i] < max {
                    if !self.advance(i)? {
                        return Ok(None);
                    }
                }
            }
        }
    }

    fn next(&mut self) -> Result<Option<Record>> {
        while let Some(ord) = self.next_ord()? {
            if let Entry::Live(r) = self.ix.entry_at(self.seg, ord)? {
                if !self.ix.shadowed(self.seg, &r.identifier)? {
                    return Ok(Some(r));
                }
            }
        }
        Ok(None)
    }
}

// ---------------------------------------------------------------- compaction

struct SegEntries<'a, S> {
    ix: &'a Index<S>,
    seg: usize,
    dir: Arc<Directory>,
    fence: usize,
    cur: Option<(StreamReader<'a, S>, u32)>,
}

impl<S: ChunkSource> SegEntries<'_, S> {
    fn next(&mut self) -> Result<Option<Entry>> {
        loop {
            if let Some((r, left)) = &mut self.cur {
                if *left > 0 {
                    *left -= 1;
                    return decode_entry(r).map(Some);
                }
                self.cur = None;
            }
            let Some(f) = self.dir.rec.get(self.fence) else {
                return Ok(None);
            };
            self.fence += 1;
            self.cur = Some(self.ix.block(self.seg, f.off, f.len)?);
        }
    }
}

/// Merge the newest-suffix run `range` (must end at the newest segment) into
/// new bounded segments with seqs from `first_seq` (above every existing seq).
/// Tombstones are dropped only when the run starts at the oldest segment.
/// The child manifest's segments are `parent[..range.start]` then the result.
pub fn compact<S: ChunkSource, K: ChunkSink + ?Sized>(
    ix: &Index<S>,
    range: Range<usize>,
    cfg: BuildConfig,
    first_seq: u64,
    sink: &mut K,
) -> Result<Vec<SegmentDesc>> {
    let n = ix.manifest.segments.len();
    if range.start >= range.end || range.end != n {
        return Err(Error::CompactionRange(
            "run must be a non-empty suffix ending at the newest segment",
        ));
    }
    if ix.manifest.max_seq().is_some_and(|m| first_seq <= m) {
        return Err(Error::CompactionRange(
            "first seq must exceed every existing seq",
        ));
    }
    if cfg.chunk_size != ix.manifest.chunk_size {
        return Err(Error::Build("chunk size differs from the manifest"));
    }
    let drop_tombstones = range.start == 0;
    let mut its = Vec::new();
    let mut heads = Vec::new();
    for seg in range {
        let mut it = SegEntries {
            ix,
            seg,
            dir: ix.dir(seg)?,
            fence: 0,
            cur: None,
        };
        heads.push(it.next()?);
        its.push(it);
    }
    build_stream(
        cfg,
        first_seq,
        || loop {
            let Some(min) = heads
                .iter()
                .flatten()
                .map(|e| e.identifier().to_owned())
                .min()
            else {
                return Ok(None);
            };
            let mut winner = None;
            for i in 0..heads.len() {
                if heads[i].as_ref().is_some_and(|e| e.identifier() == min) {
                    let e = std::mem::replace(&mut heads[i], its[i].next()?);
                    winner = e; // later (newer) segments overwrite earlier ones
                }
            }
            let e = winner.expect("min came from a head");
            if drop_tombstones && matches!(e, Entry::Tombstone(_)) {
                continue;
            }
            return Ok(Some(e));
        },
        sink,
    )
}

#[cfg(test)]
mod cache_tests {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
    use std::sync::Mutex;

    use bytes::Bytes;

    use super::*;
    use crate::chunk::MemStore;
    use crate::segment::build_segments;

    const CS: u32 = 16 * 1024;
    const REAL: u8 = 0;
    const TAMPER: u8 = 1;
    /// Second view differs from the first. That breaks the stable promise on
    /// purpose, so a test can see the later read is not hashed.
    const LIE: u8 = 2;
    const MISSING: u8 = 3;

    fn records(n: u64) -> Vec<Entry> {
        (0..n)
            .map(|i| {
                let mut infohash = [0u8; 20];
                infohash[..8].copy_from_slice(&i.to_le_bytes());
                Entry::Live(Record {
                    identifier: format!("item{i:06}"),
                    infohash,
                    title: "t".repeat(500),
                    size: i,
                    mediatype: "movies".into(),
                    collections: vec!["opensource".into()],
                })
            })
            .collect()
    }

    fn built(n: u64) -> (Manifest, MemStore) {
        let mut store = MemStore::new();
        let segs = build_segments(
            BuildConfig {
                chunk_size: CS,
                max_entries: 1_000_000,
            },
            1,
            records(n),
            &mut store,
        )
        .unwrap();
        let mut manifest = Manifest::genesis([9u8; 32], CS, 1);
        manifest.segments = segs;
        assert!(
            manifest.segments[0].chunks.len() >= 3,
            "fixture needs three chunks"
        );
        (manifest, store)
    }

    struct Counting {
        inner: MemStore,
        calls: Mutex<Vec<ChunkId>>,
    }

    impl ChunkSource for Counting {
        fn chunk(&self, id: &ChunkId) -> Result<Arc<[u8]>> {
            self.calls.lock().unwrap().push(*id);
            self.inner.chunk(id)
        }
    }

    /// Non-stable source whose bytes can be replaced under an id.
    struct Mutable {
        map: Mutex<HashMap<ChunkId, Arc<[u8]>>>,
        calls: Mutex<Vec<ChunkId>>,
    }

    impl ChunkSource for Mutable {
        fn chunk(&self, id: &ChunkId) -> Result<Arc<[u8]>> {
            self.calls.lock().unwrap().push(*id);
            self.map
                .lock()
                .unwrap()
                .get(id)
                .cloned()
                .ok_or(Error::MissingChunk(*id))
        }
    }

    struct Stable {
        chunks: HashMap<ChunkId, Bytes>,
        mode: AtomicU8,
        chunk_calls: AtomicUsize,
    }

    impl ChunkSource for Stable {
        fn chunk(&self, id: &ChunkId) -> Result<Arc<[u8]>> {
            self.chunk_calls.fetch_add(1, Ordering::Relaxed);
            self.chunks
                .get(id)
                .map(|b| Arc::<[u8]>::from(b.as_ref()))
                .ok_or(Error::MissingChunk(*id))
        }

        fn stable_chunk(&self, id: &ChunkId) -> Option<Result<Bytes>> {
            Some(match self.mode.load(Ordering::Relaxed) {
                TAMPER => Ok(Bytes::from_static(b"short")),
                LIE => Ok(Bytes::from(vec![7u8; 32])),
                MISSING => Err(Error::MissingChunk(*id)),
                _ => self.chunks.get(id).cloned().ok_or(Error::MissingChunk(*id)),
            })
        }
    }

    fn stable_from(store: &MemStore, manifest: &Manifest) -> Stable {
        let chunks = manifest.segments[0]
            .chunks
            .iter()
            .map(|r| {
                (
                    r.root,
                    Bytes::copy_from_slice(store.get(&r.root).unwrap().as_ref()),
                )
            })
            .collect();
        Stable {
            chunks,
            mode: AtomicU8::new(REAL),
            chunk_calls: AtomicUsize::new(0),
        }
    }

    fn ids_of(manifest: &Manifest) -> Vec<ChunkId> {
        manifest.segments[0].chunks.iter().map(|c| c.root).collect()
    }

    #[test]
    fn full_cache_evicts_one_entry() {
        let (manifest, store) = built(150);
        let ids = ids_of(&manifest);
        let ix = Index::open(
            manifest,
            Counting {
                inner: store,
                calls: Mutex::new(Vec::new()),
            },
        )
        .with_cache_capacity(2);
        ix.fetch(0, 0).unwrap();
        ix.fetch(0, 1).unwrap();
        ix.fetch(0, 2).unwrap();
        {
            let c = lock(&ix.cache);
            assert_eq!(c.map.len(), 2, "evict one, not the whole cache");
            assert!(!c.map.contains_key(&ids[0]));
            assert!(c.map.contains_key(&ids[1]));
            assert!(c.map.contains_key(&ids[2]));
            assert_eq!(
                c.order.iter().copied().collect::<Vec<_>>(),
                vec![ids[1], ids[2]]
            );
        }
        ix.source().calls.lock().unwrap().clear();
        ix.fetch(0, 1).unwrap();
        assert!(
            !ix.source().calls.lock().unwrap().contains(&ids[1]),
            "the survivor stays cached"
        );
        ix.fetch(0, 0).unwrap();
        assert!(ix.source().calls.lock().unwrap().contains(&ids[0]));
    }

    #[test]
    fn tampered_stable_chunk_is_not_remembered() {
        let (manifest, store) = built(150);
        let id0 = ids_of(&manifest)[0];
        let src = stable_from(&store, &manifest);
        src.mode.store(TAMPER, Ordering::Relaxed);
        let ix = Index::open(manifest, src).with_cache_capacity(2);
        assert!(matches!(ix.fetch(0, 0), Err(Error::ChunkMismatch(_))));
        assert!(!lock(&ix.cache).verified.contains(&id0));
        assert!(lock(&ix.cache).map.is_empty());
        assert!(matches!(ix.fetch(0, 0), Err(Error::ChunkMismatch(_))));
        assert_eq!(ix.source().chunk_calls.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn stable_miss_after_eviction_does_not_rehash() {
        let (manifest, store) = built(150);
        let ids = ids_of(&manifest);
        let good = store.get(&ids[0]).unwrap();
        let src = stable_from(&store, &manifest);
        let ix = Index::open(manifest, src).with_cache_capacity(2);
        assert_eq!(ix.fetch(0, 0).unwrap().as_slice(), good.as_ref());
        ix.fetch(0, 1).unwrap();
        ix.fetch(0, 2).unwrap();
        assert!(!lock(&ix.cache).map.contains_key(&ids[0]));
        assert!(lock(&ix.cache).verified.contains(&ids[0]));
        ix.source().mode.store(LIE, Ordering::Relaxed);
        assert_eq!(ix.fetch(0, 0).unwrap().as_slice(), &[7u8; 32]);
        assert_eq!(ix.source().chunk_calls.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn stable_error_does_not_fall_through_to_chunk() {
        let (manifest, store) = built(150);
        let id0 = ids_of(&manifest)[0];
        let src = stable_from(&store, &manifest);
        src.mode.store(MISSING, Ordering::Relaxed);
        let ix = Index::open(manifest, src).with_cache_capacity(2);
        assert_eq!(ix.fetch(0, 0).unwrap_err(), Error::MissingChunk(id0));
        assert_eq!(ix.source().chunk_calls.load(Ordering::Relaxed), 0);
        assert!(!lock(&ix.cache).verified.contains(&id0));
    }

    #[test]
    fn replaced_bytes_are_rechecked_after_eviction() {
        let (manifest, store) = built(150);
        let ids = ids_of(&manifest);
        let map = ids.iter().map(|id| (*id, store.get(id).unwrap())).collect();
        let ix = Index::open(
            manifest,
            Mutable {
                map: Mutex::new(map),
                calls: Mutex::new(Vec::new()),
            },
        )
        .with_cache_capacity(2);
        let good = ix.fetch(0, 0).unwrap().as_slice().to_vec();
        let mut bad = good.clone();
        bad[0] ^= 0xff;
        ix.source()
            .map
            .lock()
            .unwrap()
            .insert(ids[0], Arc::from(bad));
        assert_eq!(ix.fetch(0, 0).unwrap().as_slice(), good.as_slice());
        assert_eq!(ix.source().calls.lock().unwrap().len(), 1);
        ix.fetch(0, 1).unwrap();
        ix.fetch(0, 2).unwrap();
        assert_eq!(ix.fetch(0, 0).unwrap_err(), Error::ChunkMismatch(ids[0]));
    }
}
