use core::fmt;

use crate::chunk::ChunkId;

/// Every failure the format can report. A missing or corrupt chunk is never
/// reported as "not found": lookups return these errors instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The chunk source does not hold this chunk. Fetch it and retry the call.
    MissingChunk(ChunkId),
    /// The chunk's length, BEP 52 root or SHA-1 does not match the manifest.
    ChunkMismatch(ChunkId),
    /// Bytes do not follow the format (bad magic, overlong varint, bad range, ...).
    Decode(&'static str),
    /// A block names a codec this reader does not support.
    UnsupportedCodec(u8),
    /// Builder input violates the layout policy (unsorted, duplicate, oversized, ...).
    Build(&'static str),
    /// The builder already failed; it yields nothing further.
    Poisoned,
    /// Ed25519 signature or key is invalid.
    Signature,
    /// The manifest's publisher key is not the trusted key.
    PublisherMismatch,
    /// Compaction was asked for a range other than a non-empty newest suffix,
    /// or with a first seq that is not above every existing seq.
    CompactionRange(&'static str),
    /// A manifest is not a valid successor of its claimed parent.
    Lineage(&'static str),
    /// A chunk sink failed.
    Sink(String),
    /// Filesystem error (feature `fs`).
    Io(String),
}

pub type Result<T, E = Error> = core::result::Result<T, E>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::MissingChunk(id) => write!(f, "missing chunk {id}"),
            Error::ChunkMismatch(id) => write!(f, "chunk {id} does not match the manifest"),
            Error::Decode(m) => write!(f, "decode: {m}"),
            Error::UnsupportedCodec(c) => write!(f, "unsupported block codec {c}"),
            Error::Build(m) => write!(f, "build: {m}"),
            Error::Poisoned => write!(f, "builder already failed"),
            Error::Signature => write!(f, "invalid manifest signature or key"),
            Error::PublisherMismatch => write!(f, "manifest publisher is not the trusted key"),
            Error::CompactionRange(m) => write!(f, "compaction range: {m}"),
            Error::Lineage(m) => write!(f, "lineage: {m}"),
            Error::Sink(m) => write!(f, "chunk sink: {m}"),
            Error::Io(m) => write!(f, "io: {m}"),
        }
    }
}

impl std::error::Error for Error {}
