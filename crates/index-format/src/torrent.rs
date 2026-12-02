//! Pinned torrent layout: the file order that makes chunk roots the v2 pieces
//! roots and chunk SHA-1s the v1 piece hashes. Building the `.torrent` is the
//! serve-index-torrent lane's job.

use crate::chunk::ChunkId;
use crate::manifest::Manifest;

/// Optional last file carrying the signed manifest (`~` sorts after `s`). It
/// may span several pieces; only its last piece may be short. The torrent
/// publisher hashes it itself.
pub const MANIFEST_PATH: &str = "~manifest.ixsm";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TorrentFile {
    /// `s{seq:020}/c{index:010}`; byte order of paths = manifest order.
    pub path: String,
    /// Always the manifest's chunk size (one piece).
    pub length: u64,
    /// BEP 52 pieces root of the file.
    pub pieces_root: ChunkId,
    /// v1 piece hash of the file.
    pub sha1: [u8; 20],
}

/// One file per chunk occurrence, in manifest order (segments oldest first,
/// chunks in stream order). Repeated chunks are repeated files.
pub fn torrent_layout(m: &Manifest) -> Vec<TorrentFile> {
    let mut out = Vec::new();
    for s in &m.segments {
        for (i, c) in s.chunks.iter().enumerate() {
            out.push(TorrentFile {
                path: format!("s{:020}/c{:010}", s.seq, i),
                length: m.chunk_size as u64,
                pieces_root: c.root,
                sha1: c.sha1,
            });
        }
    }
    out
}
