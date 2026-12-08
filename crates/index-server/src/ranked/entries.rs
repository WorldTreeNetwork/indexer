//! Sequential, read-only walk over the entries of one served segment, and the
//! newest-wins merge of a whole snapshot (the full-rebuild input).
//!
//! `index-format` exposes point lookups but no entry iterator, and this change
//! may not touch that crate, so this module reads the record section of the
//! segment stream directly (the layout `SegmentBuilder` writes): from offset 0,
//! blocks of `[codec u8 = 0][count u32le][count entries]`, each starting either
//! where the previous one ended or, after zero padding, at the next chunk
//! boundary. An entry is `kind u8, identifier str` then, for a live record,
//! `infohash [20], title str, size varint, mediatype str, n varint, n × str`
//! (strings are a varint length plus UTF-8; varints are shortest-form LEB128).
//! Every chunk read is verified against the manifest through the pack.
//! Identifiers must strictly ascend and exactly `record_count` entries must be
//! found before the directory, or the walk fails.

use anyhow::{anyhow, bail, Result};
use bytes::Bytes;
use index_format::{Entry, Record, SegmentDesc};

use crate::state::Snapshot;

const BLOCK_HEADER: usize = 5;
const CODEC_RAW: u8 = 0;

/// Entries of one segment of `snap`, in identifier order.
pub struct SegEntries<'a> {
    snap: &'a Snapshot,
    desc: &'a SegmentDesc,
    cs: u64,
    /// Absolute stream position.
    pos: u64,
    chunk: Option<(u64, Bytes)>,
    left_in_block: u32,
    left: u32,
    last: Option<String>,
}

impl<'a> SegEntries<'a> {
    pub fn new(snap: &'a Snapshot, desc: &'a SegmentDesc) -> Self {
        SegEntries {
            snap,
            desc,
            cs: u64::from(snap.manifest().chunk_size),
            pos: 0,
            chunk: None,
            left_in_block: 0,
            left: desc.record_count,
            last: None,
        }
    }

    pub fn seq(&self) -> u64 {
        self.desc.seq
    }

    fn chunk_bytes(&mut self, ci: u64) -> Result<Bytes> {
        if let Some((c, b)) = &self.chunk {
            if *c == ci {
                return Ok(b.clone());
            }
        }
        let h = self
            .snap
            .chunk_at(self.desc.seq, ci as usize)
            .ok_or_else(|| anyhow!("segment {}: chunk {ci} beyond the pack", self.desc.seq))?;
        let b = h
            .verified_bytes()
            .map_err(|_| anyhow!("segment {}: chunk {ci} fails verification", self.desc.seq))?;
        self.chunk = Some((ci, b.clone()));
        Ok(b)
    }

    fn u8(&mut self) -> Result<u8> {
        if self.pos >= self.desc.dir_offset {
            bail!(
                "segment {}: record section overruns the directory",
                self.desc.seq
            );
        }
        let ci = self.pos / self.cs;
        let off = (self.pos % self.cs) as usize;
        let b = self.chunk_bytes(ci)?;
        self.pos += 1;
        Ok(b[off])
    }

    fn bytes(&mut self, n: u64) -> Result<Vec<u8>> {
        if n > self.desc.dir_offset.saturating_sub(self.pos) {
            bail!(
                "segment {}: length exceeds the record section",
                self.desc.seq
            );
        }
        let mut out = Vec::with_capacity(n as usize);
        while (out.len() as u64) < n {
            let ci = self.pos / self.cs;
            let off = (self.pos % self.cs) as usize;
            let b = self.chunk_bytes(ci)?;
            let take = ((b.len() - off) as u64).min(n - out.len() as u64) as usize;
            out.extend_from_slice(&b[off..off + take]);
            self.pos += take as u64;
        }
        Ok(out)
    }

    fn v(&mut self) -> Result<u64> {
        let mut x: u64 = 0;
        for i in 0..10u32 {
            let b = self.u8()?;
            if i == 9 && b > 1 {
                bail!("varint overflows 64 bits");
            }
            x |= u64::from(b & 0x7f) << (7 * i);
            if b & 0x80 == 0 {
                if i > 0 && b == 0 {
                    bail!("overlong varint");
                }
                return Ok(x);
            }
        }
        bail!("varint overflows 64 bits")
    }

    fn str(&mut self) -> Result<String> {
        let n = self.v()?;
        String::from_utf8(self.bytes(n)?).map_err(|_| anyhow!("invalid UTF-8"))
    }

    /// Move to the next block header, skipping chunk-end padding.
    fn open_block(&mut self) -> Result<()> {
        loop {
            let room = self.cs - self.pos % self.cs;
            if room < BLOCK_HEADER as u64 {
                self.pos += room;
                continue;
            }
            let codec = self.u8()?;
            let h = self.bytes(4)?;
            let count = u32::from_le_bytes([h[0], h[1], h[2], h[3]]);
            if codec == CODEC_RAW && count == 0 {
                // Zero padding up to the chunk boundary.
                let used = self.pos % self.cs;
                if used != 0 {
                    self.pos += self.cs - used;
                }
                continue;
            }
            if codec != CODEC_RAW {
                bail!("segment {}: unsupported block codec {codec}", self.desc.seq);
            }
            self.left_in_block = count;
            return Ok(());
        }
    }

    fn entry(&mut self) -> Result<Entry> {
        let kind = self.u8()?;
        let identifier = self.str()?;
        if identifier.is_empty() {
            bail!("empty identifier");
        }
        match kind {
            1 => Ok(Entry::Tombstone(identifier)),
            0 => {
                let infohash: [u8; 20] = self.bytes(20)?.try_into().expect("20 bytes");
                let title = self.str()?;
                let size = self.v()?;
                let mediatype = self.str()?;
                let n = self.v()?;
                if n > self.desc.dir_offset.saturating_sub(self.pos) {
                    bail!("collection count exceeds input");
                }
                let mut collections = Vec::with_capacity(n as usize);
                for _ in 0..n {
                    collections.push(self.str()?);
                }
                Ok(Entry::Live(Record {
                    identifier,
                    infohash,
                    title,
                    size,
                    mediatype,
                    collections,
                }))
            }
            k => bail!("unknown entry kind {k}"),
        }
    }

    /// The next entry, or `None` after `record_count` entries.
    pub fn next_entry(&mut self) -> Result<Option<Entry>> {
        if self.left == 0 {
            return Ok(None);
        }
        if self.left_in_block == 0 {
            self.open_block()?;
        }
        let e = self
            .entry()
            .map_err(|e| anyhow!("segment {}: {e:#}", self.desc.seq))?;
        self.left_in_block -= 1;
        self.left -= 1;
        if let Some(last) = &self.last {
            if e.identifier().as_bytes() <= last.as_bytes() {
                bail!("segment {}: identifiers not ascending", self.desc.seq);
            }
        }
        self.last = Some(e.identifier().to_owned());
        Ok(Some(e))
    }
}

/// Newest-wins merge of every segment of `snap`: each visible record once,
/// in identifier order, with the seq of the segment it came from. Tombstoned
/// identifiers are omitted.
pub struct Merged<'a> {
    its: Vec<SegEntries<'a>>,
    heads: Vec<Option<Entry>>,
}

impl<'a> Merged<'a> {
    pub fn new(snap: &'a Snapshot) -> Result<Self> {
        let mut its = Vec::new();
        let mut heads = Vec::new();
        for d in &snap.manifest().segments {
            let mut it = SegEntries::new(snap, d);
            heads.push(it.next_entry()?);
            its.push(it);
        }
        Ok(Merged { its, heads })
    }

    pub fn next_record(&mut self) -> Result<Option<(Record, u64)>> {
        loop {
            let Some(min) = self
                .heads
                .iter()
                .flatten()
                .map(|e| e.identifier())
                .min()
                .map(str::to_owned)
            else {
                return Ok(None);
            };
            let mut winner = None;
            // Manifest order is oldest first: a later segment overwrites.
            for i in 0..self.heads.len() {
                if self.heads[i]
                    .as_ref()
                    .is_some_and(|e| e.identifier() == min)
                {
                    let next = self.its[i].next_entry()?;
                    let e = std::mem::replace(&mut self.heads[i], next);
                    winner = e.map(|e| (e, self.its[i].seq()));
                }
            }
            match winner {
                Some((Entry::Live(r), seq)) => return Ok(Some((r, seq))),
                _ => continue,
            }
        }
    }
}
