//! Index format for the Internet Archive torrent index.
//!
//! Immutable sorted segments, cut into fixed-size chunks addressed by their
//! BEP 52 pieces root (SHA-1 also recorded), listed by an Ed25519-signed
//! manifest. Deltas are newer segments; newest wins per identifier. Chunk size
//! equals the torrent piece length, so mesh peers and BitTorrent clients
//! verify the same hashes. Contract: `openspec/changes/add-index-format/`.
//!
//! The core has no filesystem, network, threads or randomness and builds for
//! `wasm32-unknown-unknown`. `FsStore` is behind the `fs` feature.

mod enc;

pub mod chunk;
pub mod error;
#[cfg(feature = "fs")]
pub mod fs;
pub mod index;
pub mod manifest;
pub mod record;
pub mod segment;
pub mod torrent;
mod walk;

pub use chunk::{
    chunk_root, verify_chunk, ChunkId, ChunkRef, ChunkSink, ChunkSource, MemStore, VerifyingSource,
    DEFAULT_CHUNK_SIZE, MAX_CHUNK_SIZE, MIN_CHUNK_SIZE,
};
pub use ed25519_dalek::{SigningKey, VerifyingKey};
pub use error::{Error, Result};
#[cfg(feature = "fs")]
pub use fs::FsStore;
pub use index::{compact, Index};
pub use manifest::{Manifest, ManifestId, SignedManifest, Transition};
pub use record::{tokenize, Entry, Record, MAX_TERM_BYTES, TOKENIZER_UNICODE_VERSION};
pub use segment::{build_segments, BuildConfig, SegmentBuilder, SegmentDesc, DEFAULT_MAX_ENTRIES};
pub use torrent::{torrent_layout, TorrentFile, MANIFEST_PATH};
pub use walk::{FnChunks, SegmentChunks, SegmentEntries};
