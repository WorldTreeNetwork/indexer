//! Segment building: a streaming, greedy-packed byte stream of record blocks,
//! infohash blocks, term blocks and a directory, cut into fixed-size chunks.

use std::collections::BTreeMap;

use crate::chunk::{validate_chunk_size, ChunkRef, ChunkSink, DEFAULT_CHUNK_SIZE};
use crate::enc::{put_str, put_v, Read, Slice};
use crate::error::{Error, Result};
use crate::record::{encode_entry, tokenize, Entry};

/// Default maximum entries per segment.
pub const DEFAULT_MAX_ENTRIES: u32 = 4 * 1024 * 1024;
/// Block header: codec u8 + count u32 LE.
pub(crate) const BLOCK_HEADER: usize = 5;
pub(crate) const CODEC_RAW: u8 = 0;
const DIR_MAGIC: &[u8; 4] = b"IXSD";
const DIR_VERSION: u8 = 1;
/// Infohash index entry: 8-byte prefix + u32 LE ordinal.
pub(crate) const HASH_ENTRY: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuildConfig {
    /// Chunk size = torrent piece length. Power of two in [16 KiB, 16 MiB].
    pub chunk_size: u32,
    /// Maximum entries (records + tombstones) per segment.
    pub max_entries: u32,
}

impl Default for BuildConfig {
    fn default() -> Self {
        BuildConfig { chunk_size: DEFAULT_CHUNK_SIZE, max_entries: DEFAULT_MAX_ENTRIES }
    }
}

impl BuildConfig {
    pub fn validate(&self) -> Result<()> {
        validate_chunk_size(self.chunk_size as u64).map_err(|_| Error::Build("bad chunk size"))?;
        if self.max_entries == 0 {
            return Err(Error::Build("max_entries must be at least 1"));
        }
        Ok(())
    }
}

/// What the manifest records about one segment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SegmentDesc {
    /// Strictly ascending in manifest order; never reused by a publisher.
    pub seq: u64,
    pub min_id: String,
    pub max_id: String,
    /// Entries, tombstones included.
    pub record_count: u32,
    /// Logical stream length (end of the directory), in physical offsets.
    pub stream_len: u64,
    pub dir_offset: u64,
    pub dir_len: u64,
    pub chunks: Vec<ChunkRef>,
}

impl SegmentDesc {
    pub fn covers(&self, id: &str) -> bool {
        self.min_id.as_str() <= id && id <= self.max_id.as_str()
    }
}

// ---------------------------------------------------------------- stream writer

struct StreamWriter<'s, K: ChunkSink + ?Sized> {
    sink: &'s mut K,
    cs: usize,
    buf: Vec<u8>,
    pos: u64,
    chunks: Vec<ChunkRef>,
}

impl<'s, K: ChunkSink + ?Sized> StreamWriter<'s, K> {
    fn rem(&self) -> usize {
        self.cs - self.buf.len()
    }

    fn write(&mut self, mut b: &[u8]) -> Result<()> {
        while !b.is_empty() {
            let n = self.rem().min(b.len());
            self.buf.extend_from_slice(&b[..n]);
            b = &b[n..];
            self.pos += n as u64;
            if self.buf.len() == self.cs {
                self.flush()?;
            }
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        let bytes = std::mem::replace(&mut self.buf, Vec::with_capacity(self.cs));
        let r = ChunkRef::of(&bytes);
        self.sink.put(&r, bytes)?;
        self.chunks.push(r);
        Ok(())
    }

    /// Zero-pad to the next chunk boundary (no-op at a boundary).
    fn pad(&mut self) -> Result<()> {
        if !self.buf.is_empty() {
            let zeros = vec![0u8; self.rem()];
            self.write(&zeros)?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- greedy packer

struct Open<K> {
    start: u64,
    cap: usize,
    count: u32,
    body: Vec<u8>,
    key: K,
}

/// Greedy block packing (design.md, Layout policy).
struct Packer<K> {
    open: Option<Open<K>>,
    fences: Vec<(K, u64, u64)>,
}

impl<K> Packer<K> {
    fn new() -> Self {
        Packer { open: None, fences: Vec::new() }
    }

    fn add<S: ChunkSink + ?Sized>(&mut self, w: &mut StreamWriter<'_, S>, e: &[u8], key: K) -> Result<()> {
        if let Some(o) = &mut self.open {
            if BLOCK_HEADER + o.body.len() + e.len() <= o.cap {
                o.body.extend_from_slice(e);
                o.count += 1;
                return Ok(());
            }
            self.close(w)?;
        }
        if BLOCK_HEADER + e.len() > w.rem() {
            w.pad()?;
        }
        if BLOCK_HEADER + e.len() > w.cs {
            // Oversized: single-entry block from a chunk boundary, spanning chunks.
            let start = w.pos;
            w.write(&[CODEC_RAW])?;
            w.write(&1u32.to_le_bytes())?;
            w.write(e)?;
            self.fences.push((key, start, (BLOCK_HEADER + e.len()) as u64));
            return Ok(());
        }
        self.open = Some(Open { start: w.pos, cap: w.rem(), count: 1, body: e.to_vec(), key });
        Ok(())
    }

    fn close<S: ChunkSink + ?Sized>(&mut self, w: &mut StreamWriter<'_, S>) -> Result<()> {
        if let Some(o) = self.open.take() {
            debug_assert_eq!(o.start, w.pos);
            w.write(&[CODEC_RAW])?;
            w.write(&o.count.to_le_bytes())?;
            w.write(&o.body)?;
            self.fences.push((o.key, o.start, (BLOCK_HEADER + o.body.len()) as u64));
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- builder

/// Streaming builder for one segment. Holds its sink from construction and
/// hands every completed chunk to it during `push`. After any error it is
/// poisoned and yields no descriptor; chunks already emitted stay in the sink.
pub struct SegmentBuilder<'s, K: ChunkSink + ?Sized> {
    cfg: BuildConfig,
    seq: u64,
    w: StreamWriter<'s, K>,
    rec: Packer<(String, u32)>,
    count: u32,
    first: Option<String>,
    last: Option<String>,
    hashes: Vec<([u8; 8], u32)>,
    terms: BTreeMap<String, Vec<u32>>,
    poisoned: bool,
    scratch: Vec<u8>,
}

impl<'s, K: ChunkSink + ?Sized> SegmentBuilder<'s, K> {
    pub fn new(cfg: BuildConfig, seq: u64, sink: &'s mut K) -> Result<Self> {
        cfg.validate()?;
        let cs = cfg.chunk_size as usize;
        Ok(SegmentBuilder {
            cfg,
            seq,
            w: StreamWriter { sink, cs, buf: Vec::with_capacity(cs), pos: 0, chunks: Vec::new() },
            rec: Packer::new(),
            count: 0,
            first: None,
            last: None,
            hashes: Vec::new(),
            terms: BTreeMap::new(),
            poisoned: false,
            scratch: Vec::new(),
        })
    }

    pub fn len(&self) -> u32 {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn is_full(&self) -> bool {
        self.count >= self.cfg.max_entries
    }

    /// Chunks already handed to the sink.
    pub fn emitted_chunks(&self) -> usize {
        self.w.chunks.len()
    }

    /// Append one entry. Identifiers must be strictly ascending (bytes).
    pub fn push(&mut self, e: Entry) -> Result<()> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        let r = self.push_inner(e);
        if r.is_err() {
            self.poisoned = true;
        }
        r
    }

    fn push_inner(&mut self, e: Entry) -> Result<()> {
        if self.is_full() {
            return Err(Error::Build("segment is full"));
        }
        let id = e.identifier();
        if id.is_empty() {
            return Err(Error::Build("empty identifier"));
        }
        if let Some(last) = &self.last {
            if id.as_bytes() <= last.as_bytes() {
                return Err(Error::Build("identifiers not strictly ascending"));
            }
        }
        self.scratch.clear();
        encode_entry(&e, &mut self.scratch);
        if BLOCK_HEADER + self.scratch.len() > self.w.cs {
            return Err(Error::Build("record larger than a chunk"));
        }
        let ord = self.count;
        if let Entry::Live(r) = &e {
            let mut p = [0u8; 8];
            p.copy_from_slice(&r.infohash[..8]);
            self.hashes.push((p, ord));
            for t in tokenize(&r.title) {
                self.terms.entry(t).or_default().push(ord);
            }
        }
        let id = id.to_owned();
        let scratch = std::mem::take(&mut self.scratch);
        let added = self.rec.add(&mut self.w, &scratch, (id.clone(), ord));
        self.scratch = scratch;
        added?;
        self.count += 1;
        if self.first.is_none() {
            self.first = Some(id.clone());
        }
        self.last = Some(id);
        Ok(())
    }

    /// Write the secondary indexes and directory, pad, emit the last chunks.
    /// `None` for an empty builder (nothing was emitted).
    pub fn finish(mut self) -> Result<Option<SegmentDesc>> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        if self.count == 0 {
            return Ok(None);
        }
        self.rec.close(&mut self.w)?;

        self.hashes.sort_unstable();
        let mut hp: Packer<[u8; 8]> = Packer::new();
        for (p, ord) in std::mem::take(&mut self.hashes) {
            let mut e = [0u8; HASH_ENTRY];
            e[..8].copy_from_slice(&p);
            e[8..].copy_from_slice(&ord.to_le_bytes());
            hp.add(&mut self.w, &e, p)?;
        }
        hp.close(&mut self.w)?;

        let mut tp: Packer<String> = Packer::new();
        let mut e = Vec::new();
        for (t, ords) in std::mem::take(&mut self.terms) {
            e.clear();
            put_str(&mut e, &t);
            put_v(&mut e, ords.len() as u64);
            let mut prev = 0u32;
            for (i, &o) in ords.iter().enumerate() {
                put_v(&mut e, if i == 0 { o as u64 } else { (o - prev) as u64 });
                prev = o;
            }
            tp.add(&mut self.w, &e, t)?;
        }
        tp.close(&mut self.w)?;

        let dir = Directory {
            record_count: self.count,
            rec: self.rec.fences.drain(..).map(|((k, o), off, len)| RecFence { first: k, first_ord: o, off, len }).collect(),
            hash: hp.fences.into_iter().map(|(k, off, len)| HashFence { first: k, off, len }).collect(),
            term: tp.fences.into_iter().map(|(k, off, len)| TermFence { first: k, off, len }).collect(),
        };
        let mut d = Vec::new();
        dir.encode(&mut d);
        let dir_offset = self.w.pos;
        self.w.write(&d)?;
        let stream_len = self.w.pos;
        self.w.pad()?;
        Ok(Some(SegmentDesc {
            seq: self.seq,
            min_id: self.first.take().unwrap_or_default(),
            max_id: self.last.take().unwrap_or_default(),
            record_count: self.count,
            stream_len,
            dir_offset,
            dir_len: d.len() as u64,
            chunks: std::mem::take(&mut self.w.chunks),
        }))
    }
}

/// Build a run of segments from entries in strictly ascending identifier order,
/// cutting a new segment every `max_entries`. Seqs are `first_seq, first_seq+1, ...`.
pub fn build_segments<K: ChunkSink + ?Sized>(
    cfg: BuildConfig,
    first_seq: u64,
    entries: impl IntoIterator<Item = Entry>,
    sink: &mut K,
) -> Result<Vec<SegmentDesc>> {
    let mut it = entries.into_iter().map(Ok);
    build_stream(cfg, first_seq, || it.next().transpose(), sink)
}

pub(crate) fn build_stream<K: ChunkSink + ?Sized>(
    cfg: BuildConfig,
    first_seq: u64,
    mut next: impl FnMut() -> Result<Option<Entry>>,
    sink: &mut K,
) -> Result<Vec<SegmentDesc>> {
    cfg.validate()?;
    let mut out = Vec::new();
    let mut seq = first_seq;
    let mut pending = next()?;
    let mut last: Option<String> = None;
    while pending.is_some() {
        let mut b = SegmentBuilder::new(cfg, seq, &mut *sink)?;
        while let Some(e) = pending.take() {
            if b.is_full() {
                pending = Some(e);
                break;
            }
            if let Some(l) = &last {
                if e.identifier().as_bytes() <= l.as_bytes() {
                    return Err(Error::Build("identifiers not strictly ascending"));
                }
            }
            last = Some(e.identifier().to_owned());
            b.push(e)?;
            pending = next()?;
        }
        if let Some(d) = b.finish()? {
            out.push(d);
        }
        if pending.is_some() {
            seq = seq.checked_add(1).ok_or(Error::Build("segment seq exhausted"))?;
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- directory

#[derive(Clone, Debug)]
pub(crate) struct RecFence {
    pub first: String,
    pub first_ord: u32,
    pub off: u64,
    pub len: u64,
}

#[derive(Clone, Debug)]
pub(crate) struct HashFence {
    pub first: [u8; 8],
    pub off: u64,
    pub len: u64,
}

#[derive(Clone, Debug)]
pub(crate) struct TermFence {
    pub first: String,
    pub off: u64,
    pub len: u64,
}

#[derive(Clone, Debug)]
pub(crate) struct Directory {
    pub record_count: u32,
    pub rec: Vec<RecFence>,
    pub hash: Vec<HashFence>,
    pub term: Vec<TermFence>,
}

impl Directory {
    fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(DIR_MAGIC);
        out.push(DIR_VERSION);
        put_v(out, self.record_count as u64);
        put_v(out, self.rec.len() as u64);
        for f in &self.rec {
            put_str(out, &f.first);
            put_v(out, f.first_ord as u64);
            put_v(out, f.off);
            put_v(out, f.len);
        }
        put_v(out, self.hash.len() as u64);
        for f in &self.hash {
            out.extend_from_slice(&f.first);
            put_v(out, f.off);
            put_v(out, f.len);
        }
        put_v(out, self.term.len() as u64);
        for f in &self.term {
            put_str(out, &f.first);
            put_v(out, f.off);
            put_v(out, f.len);
        }
    }

    /// Decode and validate against the segment descriptor.
    pub(crate) fn decode(bytes: &[u8], desc: &SegmentDesc) -> Result<Directory> {
        let mut r = Slice::new(bytes);
        if &r.arr::<4>()? != DIR_MAGIC {
            return Err(Error::Decode("bad directory magic"));
        }
        if r.u8()? != DIR_VERSION {
            return Err(Error::Decode("unsupported directory version"));
        }
        let record_count = r.v_u32()?;
        if record_count != desc.record_count {
            return Err(Error::Decode("directory record count differs from manifest"));
        }
        // Each fence is at least 3 bytes; bound counts by the input before allocating.
        let count = |r: &mut Slice<'_>| -> Result<usize> {
            let n = r.v()?;
            if n > r.remaining() / 3 {
                return Err(Error::Decode("fence count exceeds input"));
            }
            Ok(n as usize)
        };
        let n = count(&mut r)?;
        let mut rec = Vec::with_capacity(n);
        for _ in 0..n {
            rec.push(RecFence { first: r.str()?, first_ord: r.v_u32()?, off: r.v()?, len: r.v()? });
        }
        let n = count(&mut r)?;
        let mut hash = Vec::with_capacity(n);
        for _ in 0..n {
            hash.push(HashFence { first: r.arr::<8>()?, off: r.v()?, len: r.v()? });
        }
        let n = count(&mut r)?;
        let mut term = Vec::with_capacity(n);
        for _ in 0..n {
            term.push(TermFence { first: r.str()?, off: r.v()?, len: r.v()? });
        }
        r.done()?;
        let d = Directory { record_count, rec, hash, term };
        d.validate(desc)?;
        Ok(d)
    }

    fn validate(&self, desc: &SegmentDesc) -> Result<()> {
        let bad = |m| Err(Error::Decode(m));
        if self.rec.is_empty() || self.rec[0].first_ord != 0 {
            return bad("record fences must start at ordinal 0");
        }
        for w in self.rec.windows(2) {
            if w[0].first.as_bytes() >= w[1].first.as_bytes() || w[0].first_ord >= w[1].first_ord {
                return bad("record fences not ascending");
            }
        }
        if self.rec.last().map(|f| f.first_ord).unwrap_or(0) >= self.record_count {
            return bad("record fence ordinal out of range");
        }
        if self.rec[0].first != desc.min_id {
            return bad("first record fence differs from manifest min_id");
        }
        for w in self.hash.windows(2) {
            if w[0].first > w[1].first {
                return bad("infohash fences not ascending");
            }
        }
        for w in self.term.windows(2) {
            if w[0].first.as_bytes() >= w[1].first.as_bytes() {
                return bad("term fences not ascending");
            }
        }
        // Blocks: in section order, non-overlapping, inside [0, dir_offset), at least a header.
        let mut end = 0u64;
        let spans = self.rec.iter().map(|f| (f.off, f.len))
            .chain(self.hash.iter().map(|f| (f.off, f.len)))
            .chain(self.term.iter().map(|f| (f.off, f.len)));
        for (off, len) in spans {
            let stop = off.checked_add(len).ok_or(Error::Decode("block range overflows"))?;
            if off < end || stop > desc.dir_offset || len < BLOCK_HEADER as u64 {
                return bad("block range invalid");
            }
            end = stop;
        }
        Ok(())
    }
}
