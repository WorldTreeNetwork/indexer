//! On-disk state of the ranked index: `g-<n>` generation directories, the
//! commit payload that pairs a commit with a manifest (design decision 3), the
//! update-eligibility rule, directory sync and generation ownership.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{anyhow, Context, Result};
use index_format::{Manifest, ManifestId, SegmentDesc};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use tantivy::Index;

use super::schema;
use crate::state::hex;

/// Pairing metadata, stored as the payload of every Tantivy commit (written
/// atomically with that commit's `meta.json`). Never a side file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Payload {
    /// Schema and analyzer version ([`schema::FORMAT`]).
    pub format: String,
    /// Hex id of the manifest the commit reflects.
    pub manifest_id: String,
    pub sequence: u64,
    /// Hex publisher key.
    pub publisher: String,
    pub chunk_size: u32,
    /// `[seq, descriptor_hash]` of every segment the commit holds.
    pub segments: Vec<(u64, String)>,
}

impl Payload {
    pub fn of(m: &Manifest, id: &ManifestId) -> Payload {
        Payload {
            format: schema::FORMAT.to_string(),
            manifest_id: hex(id),
            sequence: m.sequence,
            publisher: hex(&m.publisher),
            chunk_size: m.chunk_size,
            segments: m
                .segments
                .iter()
                .map(|s| (s.seq, descriptor_hash(s)))
                .collect(),
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("payload serializes")
    }

    pub fn from_json(s: &str) -> Option<Payload> {
        serde_json::from_str(s).ok()
    }
}

/// SHA-1 over every field of a segment descriptor, length-prefixed. Detects
/// any change of a listed segment; not a security boundary (the manifest is
/// already verified).
pub fn descriptor_hash(d: &SegmentDesc) -> String {
    let mut h = Sha1::new();
    let s = |h: &mut Sha1, b: &[u8]| {
        h.update((b.len() as u64).to_le_bytes());
        h.update(b);
    };
    h.update(d.seq.to_le_bytes());
    s(&mut h, d.min_id.as_bytes());
    s(&mut h, d.max_id.as_bytes());
    h.update(d.record_count.to_le_bytes());
    h.update(d.stream_len.to_le_bytes());
    h.update(d.dir_offset.to_le_bytes());
    h.update(d.dir_len.to_le_bytes());
    h.update((d.chunks.len() as u64).to_le_bytes());
    for c in &d.chunks {
        h.update(c.root.0);
        h.update(c.sha1);
    }
    hex(&h.finalize())
}

/// How a committed index state relates to a manifest (update eligibility).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Relation {
    /// It reflects exactly this manifest.
    Paired,
    /// Every one of its segments is still listed unchanged and every other
    /// listed segment has a higher seq: apply these seqs, in order, in place.
    Ancestor(Vec<u64>),
    /// Anything else: rebuild into a new generation.
    NotUpdatable(String),
}

/// Update eligibility of `p` against the manifest `m` (id `id`).
pub fn relate(p: &Payload, m: &Manifest, id: &ManifestId) -> Relation {
    let no = |why: &str| Relation::NotUpdatable(why.to_string());
    if p.format != schema::FORMAT {
        return no("index format differs");
    }
    if p.publisher != hex(&m.publisher) {
        return no("publisher differs");
    }
    if p.chunk_size != m.chunk_size {
        return no("chunk size differs");
    }
    if p.manifest_id == hex(id) {
        return if p.sequence == m.sequence {
            Relation::Paired
        } else {
            no("sequence differs for the same manifest id")
        };
    }
    if p.sequence >= m.sequence {
        return no("index is not older than the manifest");
    }
    let max = p.segments.iter().map(|s| s.0).max();
    let mut held = 0;
    let mut new = Vec::new();
    for s in &m.segments {
        match p.segments.iter().find(|(seq, _)| *seq == s.seq) {
            Some((_, h)) if *h == descriptor_hash(s) => held += 1,
            Some(_) => return no("a held segment changed"),
            None if max.is_none_or(|mx| s.seq > mx) => new.push(s.seq),
            None => return no("a new segment is not newer than every held segment"),
        }
    }
    if held != p.segments.len() {
        return no("a held segment is no longer listed");
    }
    // Manifest order ascends by seq, so `new` is already in apply order.
    Relation::Ancestor(new)
}

pub fn gen_dir(root: &Path, n: u64) -> PathBuf {
    root.join(format!("g-{n}"))
}

/// Every `g-<n>` directory under `root`, newest (highest `n`) first.
pub fn list_generations(root: &Path) -> Result<Vec<(u64, PathBuf)>> {
    let mut out = Vec::new();
    let rd = match std::fs::read_dir(root) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e).with_context(|| format!("reading {}", root.display())),
    };
    for e in rd {
        let e = e?;
        let name = e.file_name();
        let Some(n) = name
            .to_str()
            .and_then(|s| s.strip_prefix("g-"))
            .and_then(|s| s.parse::<u64>().ok())
        else {
            continue;
        };
        out.push((n, e.path()));
    }
    out.sort_by_key(|g| std::cmp::Reverse(g.0));
    Ok(out)
}

/// fsync a directory, making renames and creations inside it durable.
/// Tantivy 0.27 syncs `meta.json`'s temporary file but not the directory
/// after the rename, so the indexer calls this after every commit.
pub fn sync_dir(dir: &Path) -> Result<()> {
    std::fs::File::open(dir)
        .and_then(|f| f.sync_all())
        .with_context(|| format!("syncing directory {}", dir.display()))
}

/// The payload of the last commit of `index`, if any and parsable.
pub fn read_payload(index: &Index) -> Option<Payload> {
    index
        .load_metas()
        .ok()?
        .payload
        .as_deref()
        .and_then(Payload::from_json)
}

/// One generation directory and the Tantivy `Index` over it. Exactly one
/// `Arc<Generation>` exists per directory; its writer and every reader built
/// from it share it, so the directory outlives all of them. Deleted on drop
/// only once retired (decision 9, generation ownership).
pub struct Generation {
    n: u64,
    dir: PathBuf,
    index: Index,
    retired: AtomicBool,
}

impl Generation {
    fn finish_open(mut index: Index, search_threads: usize) -> Result<Index> {
        schema::register(&index)?;
        if search_threads > 1 {
            index.set_multithread_executor(search_threads)?;
        }
        Ok(index)
    }

    /// Open an existing generation. Errors if it is not a readable Tantivy index.
    pub fn open(n: u64, dir: PathBuf, search_threads: usize) -> Result<Generation> {
        let index =
            Index::open_in_dir(&dir).map_err(|e| anyhow!("opening {}: {e}", dir.display()))?;
        if index.schema() != schema::schema() {
            return Err(anyhow!("{}: schema differs", dir.display()));
        }
        let index = Self::finish_open(index, search_threads)?;
        Ok(Generation {
            n,
            dir,
            index,
            retired: AtomicBool::new(false),
        })
    }

    /// Create a new empty generation directory. It holds no payload commit
    /// until the build commits, so a crash before then leaves it incomplete.
    pub fn create(n: u64, dir: PathBuf, search_threads: usize) -> Result<Generation> {
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let index = Index::create_in_dir(&dir, schema::schema())
            .map_err(|e| anyhow!("creating index in {}: {e}", dir.display()))?;
        let g = Generation {
            n,
            dir,
            index: Self::finish_open(index, search_threads)?,
            retired: AtomicBool::new(false),
        };
        Ok(g)
    }

    pub fn n(&self) -> u64 {
        self.n
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn index(&self) -> &Index {
        &self.index
    }

    /// Mark for deletion when the last user drops it. Idempotent.
    pub fn retire(&self) {
        self.retired.store(true, Ordering::SeqCst);
    }

    pub fn is_retired(&self) -> bool {
        self.retired.load(Ordering::SeqCst)
    }
}

impl Drop for Generation {
    fn drop(&mut self) {
        if self.is_retired() {
            match std::fs::remove_dir_all(&self.dir) {
                Ok(()) => tracing::info!(dir = %self.dir.display(), "search generation deleted"),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    tracing::warn!(dir = %self.dir.display(), error = %e, "deleting search generation failed")
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use index_format::ChunkRef;

    fn seg(seq: u64, tag: u8) -> SegmentDesc {
        SegmentDesc {
            seq,
            min_id: "a".into(),
            max_id: "z".into(),
            record_count: 3,
            stream_len: 100,
            dir_offset: 80,
            dir_len: 20,
            chunks: vec![ChunkRef::of(&[tag; 64])],
        }
    }

    fn man(sequence: u64, segs: Vec<SegmentDesc>) -> (Manifest, ManifestId) {
        let mut m = Manifest::genesis([7; 32], 16384, 1);
        m.sequence = sequence;
        m.segments = segs;
        (m, [sequence as u8; 32])
    }

    #[test]
    fn paired() {
        let (m, id) = man(2, vec![seg(1, 1), seg(2, 2)]);
        let p = Payload::of(&m, &id);
        assert_eq!(relate(&p, &m, &id), Relation::Paired);
    }

    #[test]
    fn append_ancestor() {
        let (m1, id1) = man(1, vec![seg(1, 1)]);
        let (m2, id2) = man(3, vec![seg(1, 1), seg(4, 4), seg(5, 5)]);
        let p = Payload::of(&m1, &id1);
        assert_eq!(relate(&p, &m2, &id2), Relation::Ancestor(vec![4, 5]));
        // Same segments under a new manifest id: an ancestor with nothing to apply.
        let (m3, id3) = man(4, vec![seg(1, 1)]);
        assert_eq!(relate(&p, &m3, &id3), Relation::Ancestor(vec![]));
    }

    #[test]
    fn not_updatable() {
        let (m1, id1) = man(2, vec![seg(1, 1), seg(2, 2)]);
        let p = Payload::of(&m1, &id1);
        let bad = |m: &Manifest, id: &ManifestId| {
            assert!(
                matches!(relate(&p, m, id), Relation::NotUpdatable(_)),
                "{m:?}"
            )
        };
        // A segment dropped (compaction).
        let (m, id) = man(3, vec![seg(3, 3)]);
        bad(&m, &id);
        let (m, id) = man(3, vec![seg(2, 2), seg(3, 3)]);
        bad(&m, &id);
        // A held segment with another descriptor.
        let (m, id) = man(3, vec![seg(1, 1), seg(2, 9), seg(3, 3)]);
        bad(&m, &id);
        // A new segment below a held one.
        let mut p2 = p.clone();
        p2.segments = vec![
            (1, descriptor_hash(&seg(1, 1))),
            (5, descriptor_hash(&seg(5, 5))),
        ];
        let (m, id) = man(3, vec![seg(1, 1), seg(3, 3), seg(5, 5)]);
        assert!(matches!(relate(&p2, &m, &id), Relation::NotUpdatable(_)));
        // Another publisher, chunk size or format.
        let (mut m, id) = man(3, vec![seg(1, 1), seg(2, 2), seg(3, 3)]);
        assert_eq!(relate(&p, &m, &id), Relation::Ancestor(vec![3]));
        m.publisher = [8; 32];
        bad(&m, &id);
        let (mut m, id) = man(3, vec![seg(1, 1), seg(2, 2)]);
        m.chunk_size = 32768;
        bad(&m, &id);
        let (m, id) = man(3, vec![seg(1, 1), seg(2, 2)]);
        let mut p3 = p.clone();
        p3.format = "ranked-title/0".into();
        assert!(matches!(relate(&p3, &m, &id), Relation::NotUpdatable(_)));
        // Not older than the manifest (another manifest at the same sequence).
        let (m, _) = man(2, vec![seg(1, 1), seg(2, 2), seg(3, 3)]);
        bad(&m, &[99; 32]);
    }

    #[test]
    fn payload_round_trip_and_garbage() {
        let (m, id) = man(2, vec![seg(1, 1)]);
        let p = Payload::of(&m, &id);
        assert_eq!(Payload::from_json(&p.to_json()), Some(p));
        assert_eq!(Payload::from_json("{\"format\":1}"), None);
        assert_eq!(Payload::from_json("not json"), None);
    }
}
