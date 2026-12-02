//! Reading an index: lazy directories, verified chunk reads, newest-wins
//! visibility, streaming title intersection, and suffix compaction.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::chunk::{ChunkId, ChunkSink, ChunkSource, VerifyingSource};
use crate::enc::Read;
use crate::error::{Error, Result};
use crate::manifest::Manifest;
use crate::record::{decode_entry, tokenize, Entry, Record};
use crate::segment::{build_stream, BuildConfig, Directory, SegmentDesc, CODEC_RAW, HASH_ENTRY};

const DEFAULT_CACHE_CHUNKS: usize = 64;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A queryable index over a verified manifest and a chunk source. Every chunk
/// read is checked against the manifest. Directories load lazily, so a sparse
/// source only needs the chunks a lookup touches.
pub struct Index<S> {
    manifest: Manifest,
    src: VerifyingSource<S>,
    dirs: Mutex<Vec<Option<Arc<Directory>>>>,
    cache: Mutex<HashMap<ChunkId, Arc<[u8]>>>,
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
            cache: Mutex::new(HashMap::new()),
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

    fn fetch(&self, seg: usize, ci: u64) -> Result<Arc<[u8]>> {
        let desc = &self.manifest.segments[seg];
        let r = desc.chunks.get(ci as usize).ok_or(Error::Decode("offset beyond segment"))?;
        if let Some(b) = lock(&self.cache).get(&r.root) {
            return Ok(b.clone());
        }
        let b = self.src.chunk(&r.root)?;
        if self.cache_cap > 0 {
            let mut c = lock(&self.cache);
            if c.len() >= self.cache_cap {
                c.clear();
            }
            c.insert(r.root, b.clone());
        }
        Ok(b)
    }

    fn reader(&self, seg: usize, off: u64, len: u64) -> Result<StreamReader<'_, S>> {
        let end = off.checked_add(len).ok_or(Error::Decode("range overflows"))?;
        let desc = &self.manifest.segments[seg];
        if end > desc.stream_len {
            return Err(Error::Decode("range beyond stream"));
        }
        Ok(StreamReader { ix: self, seg, pos: off, end, cur: None })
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
        let bytes = self.reader(seg, desc.dir_offset, desc.dir_len)?.bytes(desc.dir_len)?;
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
        let i = d.rec.partition_point(|f| f.first.as_bytes() <= id.as_bytes());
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
            let start = d.hash.partition_point(|f| f.first < prefix).saturating_sub(1);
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
        let i = d.term.partition_point(|f| f.first.as_bytes() <= term.as_bytes());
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
                    return Ok(Some(Postings { r, left: n, cur: None, limit: d.record_count }))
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
                let mut s = SegMatches { ix: self, seg, lists, heads: Vec::new(), started: false, done: false };
                let head = s.next()?;
                streams.push((s, head));
            }
        }
        let mut out = Vec::new();
        while out.len() < limit {
            let mut best: Option<usize> = None;
            for (i, (_, h)) in streams.iter().enumerate() {
                if let Some(r) = h {
                    if best.is_none_or(|b| r.identifier < streams[b].1.as_ref().unwrap().identifier) {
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
    cur: Option<(u64, Arc<[u8]>)>,
}

impl<S: ChunkSource> StreamReader<'_, S> {
    fn chunk(&mut self) -> Result<(usize, Arc<[u8]>)> {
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
        Ok(b[off])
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
            let n = (b.len() - off).min(buf.len() - done);
            buf[done..done + n].copy_from_slice(&b[off..off + n]);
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
            Some(p) => (p as u64).checked_add(d).ok_or(Error::Decode("posting overflows"))?,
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
            let Some(f) = self.dir.rec.get(self.fence) else { return Ok(None) };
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
        return Err(Error::CompactionRange("run must be a non-empty suffix ending at the newest segment"));
    }
    if ix.manifest.max_seq().is_some_and(|m| first_seq <= m) {
        return Err(Error::CompactionRange("first seq must exceed every existing seq"));
    }
    if cfg.chunk_size != ix.manifest.chunk_size {
        return Err(Error::Build("chunk size differs from the manifest"));
    }
    let drop_tombstones = range.start == 0;
    let mut its = Vec::new();
    let mut heads = Vec::new();
    for seg in range {
        let mut it = SegEntries { ix, seg, dir: ix.dir(seg)?, fence: 0, cur: None };
        heads.push(it.next()?);
        its.push(it);
    }
    build_stream(
        cfg,
        first_seq,
        || loop {
            let Some(min) = heads.iter().flatten().map(|e| e.identifier().to_owned()).min() else {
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
