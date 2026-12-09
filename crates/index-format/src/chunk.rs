//! Chunks: fixed-size, BEP 52 addressed, with SHA-1 recorded for v1 torrents.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use bytes::Bytes;
use sha1::Sha1;
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::manifest::Manifest;

/// BEP 52 leaf block size.
pub const BLOCK_SIZE: usize = 16 * 1024;
pub const MIN_CHUNK_SIZE: u32 = 16 * 1024;
pub const MAX_CHUNK_SIZE: u32 = 16 * 1024 * 1024;
pub const DEFAULT_CHUNK_SIZE: u32 = 256 * 1024;

/// A chunk's address: its BEP 52 pieces root (SHA-256 merkle root over 16 KiB blocks).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ChunkId(pub [u8; 32]);

impl ChunkId {
    pub fn to_hex(&self) -> String {
        crate::enc::hex(&self.0)
    }

    pub fn from_hex(s: &str) -> Option<Self> {
        if s.len() != 64 {
            return None;
        }
        let mut out = [0u8; 32];
        for (i, o) in out.iter_mut().enumerate() {
            *o = u8::from_str_radix(s.get(2 * i..2 * i + 2)?, 16).ok()?;
        }
        Some(ChunkId(out))
    }
}

impl fmt::Display for ChunkId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl fmt::Debug for ChunkId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ChunkId({})", self.to_hex())
    }
}

/// The two hashes the manifest signs for each chunk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ChunkRef {
    /// BEP 52 pieces root; the chunk's address and its v2 torrent file root.
    pub root: ChunkId,
    /// SHA-1 of the chunk; its v1 piece hash in the pinned torrent layout.
    pub sha1: [u8; 20],
}

impl ChunkRef {
    pub fn of(data: &[u8]) -> Self {
        ChunkRef {
            root: chunk_root(data),
            sha1: sha1(data),
        }
    }
}

fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

/// BEP 52 merkle root: leaves are SHA-256 of each 16 KiB block (the last may
/// be shorter); the leaf layer is padded with zero hashes to a power of two.
pub fn chunk_root(data: &[u8]) -> ChunkId {
    let mut layer: Vec<[u8; 32]> = data.chunks(BLOCK_SIZE).map(|b| sha256(&[b])).collect();
    if layer.is_empty() {
        layer.push(sha256(&[]));
    }
    layer.resize(layer.len().next_power_of_two(), [0u8; 32]);
    while layer.len() > 1 {
        layer = layer.chunks(2).map(|p| sha256(&[&p[0], &p[1]])).collect();
    }
    ChunkId(layer[0])
}

pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h = Sha1::new();
    h.update(data);
    h.finalize().into()
}

/// Accept a chunk size only if it is a power of two in [16 KiB, 16 MiB].
pub fn validate_chunk_size(cs: u64) -> Result<u32> {
    if cs.is_power_of_two() && cs >= MIN_CHUNK_SIZE as u64 && cs <= MAX_CHUNK_SIZE as u64 {
        Ok(cs as u32)
    } else {
        Err(Error::Decode(
            "chunk size must be a power of two in [16 KiB, 16 MiB]",
        ))
    }
}

/// Check one chunk's bytes against its manifest reference: exact length, root, SHA-1.
pub fn verify_chunk(r: &ChunkRef, chunk_size: u32, bytes: &[u8]) -> Result<()> {
    if bytes.len() != chunk_size as usize || chunk_root(bytes) != r.root || sha1(bytes) != r.sha1 {
        return Err(Error::ChunkMismatch(r.root));
    }
    Ok(())
}

/// Where a builder puts finished chunks.
pub trait ChunkSink {
    fn put(&mut self, r: &ChunkRef, bytes: Vec<u8>) -> Result<()>;
}

impl<T: ChunkSink + ?Sized> ChunkSink for &mut T {
    fn put(&mut self, r: &ChunkRef, bytes: Vec<u8>) -> Result<()> {
        (**self).put(r, bytes)
    }
}

/// Where a reader gets chunks. A miss is `Error::MissingChunk(id)`: fetch the
/// chunk (mesh, HTTP), add it to the source, retry the same call.
pub trait ChunkSource {
    fn chunk(&self, id: &ChunkId) -> Result<Arc<[u8]>>;

    /// A view of `id` that is immutable and byte-identical on every successful
    /// call, for the life of this source.
    ///
    /// `None` means this source will not promise that. Callers then use
    /// [`chunk`](ChunkSource::chunk) and check every read. `MemStore` and
    /// `FsStore` return `None`: an id can be replaced, or the file re-read.
    ///
    /// `Some` means the caller may check one successful view and trust later
    /// views of that id. `Some(Err(_))` is a finished read: the caller must
    /// not fall through to `chunk`, or a budget and a read counter are
    /// charged twice.
    ///
    /// A pack rewritten in place after its first successful check is not
    /// detected by lookups until the next manifest adoption.
    fn stable_chunk(&self, _id: &ChunkId) -> Option<Result<Bytes>> {
        None
    }
}

impl<T: ChunkSource + ?Sized> ChunkSource for &T {
    fn chunk(&self, id: &ChunkId) -> Result<Arc<[u8]>> {
        (**self).chunk(id)
    }
    fn stable_chunk(&self, id: &ChunkId) -> Option<Result<Bytes>> {
        (**self).stable_chunk(id)
    }
}

impl<T: ChunkSource + ?Sized> ChunkSource for Arc<T> {
    fn chunk(&self, id: &ChunkId) -> Result<Arc<[u8]>> {
        (**self).chunk(id)
    }
    fn stable_chunk(&self, id: &ChunkId) -> Option<Result<Bytes>> {
        (**self).stable_chunk(id)
    }
}

impl<T: ChunkSource + ?Sized> ChunkSource for Box<T> {
    fn chunk(&self, id: &ChunkId) -> Result<Arc<[u8]>> {
        (**self).chunk(id)
    }
    fn stable_chunk(&self, id: &ChunkId) -> Option<Result<Bytes>> {
        (**self).stable_chunk(id)
    }
}

/// In-memory chunk store; both a sink and a source. Does not verify on put.
#[derive(Default, Clone)]
pub struct MemStore {
    map: HashMap<ChunkId, Arc<[u8]>>,
}

impl MemStore {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn insert(&mut self, id: ChunkId, bytes: impl Into<Arc<[u8]>>) {
        self.map.insert(id, bytes.into());
    }
    pub fn remove(&mut self, id: &ChunkId) -> Option<Arc<[u8]>> {
        self.map.remove(id)
    }
    pub fn get(&self, id: &ChunkId) -> Option<Arc<[u8]>> {
        self.map.get(id).cloned()
    }
    pub fn contains(&self, id: &ChunkId) -> bool {
        self.map.contains_key(id)
    }
    pub fn len(&self) -> usize {
        self.map.len()
    }
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
    pub fn ids(&self) -> impl Iterator<Item = &ChunkId> {
        self.map.keys()
    }
}

impl ChunkSink for MemStore {
    fn put(&mut self, r: &ChunkRef, bytes: Vec<u8>) -> Result<()> {
        self.map.insert(r.root, bytes.into());
        Ok(())
    }
}

impl ChunkSource for MemStore {
    fn chunk(&self, id: &ChunkId) -> Result<Arc<[u8]>> {
        self.get(id).ok_or(Error::MissingChunk(*id))
    }
}

/// Wraps a source and checks every chunk it returns against a manifest
/// (length, BEP 52 root, SHA-1). Ids the manifest does not list are refused.
pub struct VerifyingSource<S> {
    inner: S,
    chunk_size: u32,
    sha1: HashMap<ChunkId, [u8; 20]>,
}

impl<S: ChunkSource> VerifyingSource<S> {
    pub fn new(inner: S, manifest: &Manifest) -> Self {
        let sha1 = manifest.chunk_refs().map(|r| (r.root, r.sha1)).collect();
        VerifyingSource {
            inner,
            chunk_size: manifest.chunk_size,
            sha1,
        }
    }
    pub fn inner(&self) -> &S {
        &self.inner
    }
}

impl<S: ChunkSource> ChunkSource for VerifyingSource<S> {
    fn chunk(&self, id: &ChunkId) -> Result<Arc<[u8]>> {
        let sha1 = *self.sha1.get(id).ok_or(Error::ChunkMismatch(*id))?;
        let bytes = self.inner.chunk(id)?;
        verify_chunk(&ChunkRef { root: *id, sha1 }, self.chunk_size, &bytes)?;
        Ok(bytes)
    }

    /// Stays `None`. Forwarding the inner view would skip the check this
    /// wrapper exists to perform. A caller that wants a stable view asks the
    /// inner source and checks the bytes itself.
    fn stable_chunk(&self, _id: &ChunkId) -> Option<Result<Bytes>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Vectors computed independently in Python (hashlib) from the BEP 52 text:
    // leaves = sha256(16 KiB block), padded with 32 zero bytes to a power of two.
    #[test]
    fn bep52_vectors() {
        let d: Vec<u8> = (0..262144u32).map(|i| (i % 251) as u8).collect();
        assert_eq!(
            chunk_root(&d).to_hex(),
            "936f20cb9f0648c16ce2556795f1cc50ad21a3e3ec53ed8a6e554a75f8a4357f"
        );
        assert_eq!(
            crate::enc::hex(&sha1(&d)),
            "8e2ba8c6fd3d3fd6c2c073443b18f4f484639dd3"
        );
        let d3: Vec<u8> = (0..(3 * 16384 + 100) as u32)
            .map(|i| (i % 251) as u8)
            .collect();
        assert_eq!(
            chunk_root(&d3).to_hex(),
            "b1962ec2f88a1abe430091423d0d9763a8b5c28c5968fbf85f35b3a967ef9028"
        );
        assert_eq!(
            chunk_root(&[0u8; 16384]).to_hex(),
            "4fe7b59af6de3b665b67788cc2f99892ab827efae3a467342b3bb4e3bc8e5bfe"
        );
    }

    #[test]
    fn chunk_size_bounds() {
        assert!(validate_chunk_size(16384).is_ok());
        assert!(validate_chunk_size(1 << 24).is_ok());
        assert!(validate_chunk_size(8192).is_err());
        assert!(validate_chunk_size(1 << 25).is_err());
        assert!(validate_chunk_size(3 * 16384).is_err());
    }

    #[test]
    fn hex_round_trip() {
        let id = chunk_root(b"x");
        assert_eq!(ChunkId::from_hex(&id.to_hex()), Some(id));
    }
}
