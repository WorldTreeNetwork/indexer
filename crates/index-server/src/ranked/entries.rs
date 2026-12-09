//! Sequential, read-only walk over the entries of one served segment, and the
//! newest-wins merge of a whole snapshot (the full-rebuild input).
//!
//! The record-section layout lives in `index-format`'s `SegmentEntries`.
//! This module only supplies the segment's pack chunks and merges segments.
//! Each chunk comes from `Pack::verified`: one hash per chunk per process,
//! then a zero-copy view. The iterator is opened preverified so the catalogue
//! walk does not hash that chunk again. A corrupt chunk fails the walk.

use std::sync::Arc;

use anyhow::{anyhow, bail, Result};
use bytes::Bytes;
use index_format::{
    Entry, Error as FormatError, Record, SegmentChunks, SegmentDesc, SegmentEntries,
};

use crate::state::Snapshot;
use crate::store::Pack;

struct PackChunks {
    pack: Arc<Pack>,
}

impl SegmentChunks for PackChunks {
    type Chunk = Bytes;

    fn chunk(&mut self, index: usize) -> index_format::Result<Bytes> {
        if index >= self.pack.chunk_count() {
            return Err(FormatError::Decode("offset beyond segment"));
        }
        self.pack.verified(index).map_err(|_| {
            let root = self
                .pack
                .chunk_ref(index)
                .expect("index checked against chunk_count")
                .root;
            FormatError::ChunkMismatch(root)
        })
    }
}

/// Entries of one segment of `snap`, in identifier order.
pub struct SegEntries<'a> {
    seq: u64,
    inner: Option<SegmentEntries<'a, PackChunks>>,
}

impl<'a> SegEntries<'a> {
    pub fn new(snap: &'a Snapshot, desc: &'a SegmentDesc) -> Self {
        let inner = snap.pack(desc.seq).map(|pack| {
            SegmentEntries::open_preverified(desc, snap.manifest().chunk_size, PackChunks { pack })
        });
        SegEntries {
            seq: desc.seq,
            inner,
        }
    }

    pub fn seq(&self) -> u64 {
        self.seq
    }

    /// The next entry, or `None` after `record_count` entries.
    pub fn next_entry(&mut self) -> Result<Option<Entry>> {
        let Some(inner) = self.inner.as_mut() else {
            bail!("segment {}: has no pack", self.seq);
        };
        inner
            .next_entry()
            .map_err(|e| anyhow!("segment {}: {e}", self.seq))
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
