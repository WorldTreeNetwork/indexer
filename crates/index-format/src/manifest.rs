//! The signed manifest: canonical body, Ed25519 envelope, lineage.

use std::collections::{HashMap, HashSet};

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};

use crate::chunk::{validate_chunk_size, ChunkId, ChunkRef};
use crate::enc::{put_str, put_v, Read, Slice};
use crate::error::{Error, Result};
use crate::segment::SegmentDesc;

const BODY_MAGIC: &[u8; 4] = b"IXMF";
const BODY_VERSION: u8 = 1;
const FILE_MAGIC: &[u8; 4] = b"IXSM";
/// Domain-separation prefix of the signed message.
pub const SIGNING_DOMAIN: &[u8] = b"index-format/manifest/v1\0";

/// SHA-256 of a signed manifest file.
pub type ManifestId = [u8; 32];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    /// Ed25519 public key of the publisher.
    pub publisher: [u8; 32],
    pub sequence: u64,
    /// Id of the parent manifest, if any.
    pub parent: Option<ManifestId>,
    pub created_unix: u64,
    pub chunk_size: u32,
    /// Oldest first.
    pub segments: Vec<SegmentDesc>,
}

/// How a child manifest relates to its parent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transition {
    /// The parent's segments are a prefix of the child's.
    Append,
    /// Anything else (e.g. compaction).
    Rewrite,
}

impl Manifest {
    /// An empty first manifest of a lineage.
    pub fn genesis(publisher: [u8; 32], chunk_size: u32, created_unix: u64) -> Self {
        Manifest { publisher, sequence: 0, parent: None, created_unix, chunk_size, segments: Vec::new() }
    }

    /// The next manifest in this lineage with the given segment list.
    pub fn successor(&self, self_id: ManifestId, segments: Vec<SegmentDesc>, created_unix: u64) -> Self {
        Manifest {
            publisher: self.publisher,
            sequence: self.sequence + 1,
            parent: Some(self_id),
            created_unix,
            chunk_size: self.chunk_size,
            segments,
        }
    }

    /// Every chunk reference, in manifest order (duplicates included).
    pub fn chunk_refs(&self) -> impl Iterator<Item = &ChunkRef> {
        self.segments.iter().flat_map(|s| s.chunks.iter())
    }

    pub fn max_seq(&self) -> Option<u64> {
        self.segments.last().map(|s| s.seq)
    }

    /// Distinct chunk refs of `self` whose root is not in `older`, in
    /// first-occurrence order. Works against any older manifest.
    pub fn missing_chunks(&self, older: &Manifest) -> Vec<ChunkRef> {
        let have: HashSet<ChunkId> = older.chunk_refs().map(|r| r.root).collect();
        let mut seen = HashSet::new();
        self.chunk_refs().filter(|r| !have.contains(&r.root) && seen.insert(r.root)).copied().collect()
    }

    /// Freshness helper: callers refuse a manifest that is not newer than the
    /// one they retain. A valid signature is not proof of freshness.
    pub fn is_newer_than(&self, retained: &Manifest) -> bool {
        self.sequence > retained.sequence
    }

    /// Validate `self` as a child of `parent` (whose id is `parent_id`).
    pub fn check_successor(&self, parent: &Manifest, parent_id: &ManifestId) -> Result<Transition> {
        if self.parent.as_ref() != Some(parent_id) {
            return Err(Error::Lineage("parent id does not match"));
        }
        if self.sequence <= parent.sequence {
            return Err(Error::Lineage("sequence not greater than parent"));
        }
        if self.publisher != parent.publisher {
            return Err(Error::Lineage("publisher changed"));
        }
        if self.chunk_size != parent.chunk_size {
            return Err(Error::Lineage("chunk size changed; start a new lineage"));
        }
        let is_prefix = parent.segments.len() <= self.segments.len()
            && parent.segments.iter().zip(&self.segments).all(|(a, b)| a == b);
        Ok(if is_prefix { Transition::Append } else { Transition::Rewrite })
    }

    pub(crate) fn encode_body(&self) -> Vec<u8> {
        let mut o = Vec::new();
        o.extend_from_slice(BODY_MAGIC);
        o.push(BODY_VERSION);
        o.extend_from_slice(&self.publisher);
        put_v(&mut o, self.sequence);
        match &self.parent {
            None => o.push(0),
            Some(p) => {
                o.push(1);
                o.extend_from_slice(p);
            }
        }
        put_v(&mut o, self.created_unix);
        put_v(&mut o, self.chunk_size as u64);
        put_v(&mut o, self.segments.len() as u64);
        for s in &self.segments {
            put_v(&mut o, s.seq);
            put_str(&mut o, &s.min_id);
            put_str(&mut o, &s.max_id);
            put_v(&mut o, s.record_count as u64);
            put_v(&mut o, s.stream_len);
            put_v(&mut o, s.dir_offset);
            put_v(&mut o, s.dir_len);
            put_v(&mut o, s.chunks.len() as u64);
            for c in &s.chunks {
                o.extend_from_slice(&c.root.0);
                o.extend_from_slice(&c.sha1);
            }
        }
        o
    }

    pub(crate) fn decode_body(b: &[u8]) -> Result<Manifest> {
        let mut r = Slice::new(b);
        if &r.arr::<4>()? != BODY_MAGIC {
            return Err(Error::Decode("bad manifest magic"));
        }
        if r.u8()? != BODY_VERSION {
            return Err(Error::Decode("unsupported manifest version"));
        }
        let publisher = r.arr::<32>()?;
        let sequence = r.v()?;
        let parent = match r.u8()? {
            0 => None,
            1 => Some(r.arr::<32>()?),
            _ => return Err(Error::Decode("bad parent flag")),
        };
        let created_unix = r.v()?;
        let chunk_size = validate_chunk_size(r.v()?)?;
        let n = r.v()?;
        // A segment descriptor takes well over 8 bytes.
        if n > r.remaining() / 8 {
            return Err(Error::Decode("segment count exceeds input"));
        }
        let mut segments = Vec::with_capacity(n as usize);
        let mut sha1_of: HashMap<ChunkId, [u8; 20]> = HashMap::new();
        for _ in 0..n {
            let seq = r.v()?;
            let min_id = r.str()?;
            let max_id = r.str()?;
            let record_count = r.v_u32()?;
            let stream_len = r.v()?;
            let dir_offset = r.v()?;
            let dir_len = r.v()?;
            let nchunks = r.v()?;
            if record_count == 0 {
                return Err(Error::Decode("empty segment"));
            }
            if min_id.is_empty() || min_id.as_bytes() > max_id.as_bytes() {
                return Err(Error::Decode("bad identifier range"));
            }
            if dir_offset.checked_add(dir_len) != Some(stream_len) || dir_len == 0 {
                return Err(Error::Decode("directory range does not end the stream"));
            }
            if nchunks != stream_len.div_ceil(chunk_size as u64) {
                return Err(Error::Decode("chunk count does not cover stream length"));
            }
            if nchunks > r.remaining() / 52 {
                return Err(Error::Decode("chunk count exceeds input"));
            }
            let mut chunks = Vec::with_capacity(nchunks as usize);
            for _ in 0..nchunks {
                let root = ChunkId(r.arr::<32>()?);
                let sha1 = r.arr::<20>()?;
                if *sha1_of.entry(root).or_insert(sha1) != sha1 {
                    return Err(Error::Decode("repeated chunk root with different sha1"));
                }
                chunks.push(ChunkRef { root, sha1 });
            }
            if let Some(prev) = segments.last() {
                let prev: &SegmentDesc = prev;
                if seq <= prev.seq {
                    return Err(Error::Decode("segment seqs not strictly ascending"));
                }
            }
            segments.push(SegmentDesc { seq, min_id, max_id, record_count, stream_len, dir_offset, dir_len, chunks });
        }
        r.done()?;
        Ok(Manifest { publisher, sequence, parent, created_unix, chunk_size, segments })
    }

    /// Sign with the publisher's key. The key must match `publisher`.
    pub fn sign(&self, key: &SigningKey) -> Result<SignedManifest> {
        if key.verifying_key().to_bytes() != self.publisher {
            return Err(Error::PublisherMismatch);
        }
        // Round-trip the body so we never sign something readers would reject.
        let body = self.encode_body();
        Manifest::decode_body(&body)?;
        let sig = key.sign(&signing_message(&body));
        let mut bytes = Vec::with_capacity(body.len() + 80);
        bytes.extend_from_slice(FILE_MAGIC);
        put_v(&mut bytes, body.len() as u64);
        bytes.extend_from_slice(&body);
        bytes.extend_from_slice(&sig.to_bytes());
        Ok(SignedManifest { bytes })
    }
}

fn signing_message(body: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(SIGNING_DOMAIN.len() + body.len());
    m.extend_from_slice(SIGNING_DOMAIN);
    m.extend_from_slice(body);
    m
}

/// A signed manifest file: `"IXSM" · v body_len · body · signature[64]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedManifest {
    bytes: Vec<u8>,
}

impl SignedManifest {
    /// Parse the envelope (magic, canonical length, exact size). Does not verify.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        let s = SignedManifest { bytes };
        s.split()?;
        Ok(s)
    }

    fn split(&self) -> Result<(&[u8], [u8; 64])> {
        let mut r = Slice::new(&self.bytes);
        if &r.arr::<4>()? != FILE_MAGIC {
            return Err(Error::Decode("bad signed manifest magic"));
        }
        let n = r.v()?;
        if r.remaining().checked_sub(64) != Some(n) {
            return Err(Error::Decode("signed manifest length mismatch"));
        }
        let start = r.pos();
        let body = &self.bytes[start..start + n as usize];
        r.skip(n)?;
        let sig = r.arr::<64>()?;
        r.done()?;
        Ok((body, sig))
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        self.bytes.clone()
    }

    /// SHA-256 of the whole signed file.
    pub fn id(&self) -> ManifestId {
        Sha256::digest(&self.bytes).into()
    }

    /// Strict Ed25519 verification with the caller's trusted key; the embedded
    /// publisher must equal it; the body must decode under every rule.
    pub fn verify(&self, trusted: &VerifyingKey) -> Result<Manifest> {
        let (body, sig) = self.split()?;
        let sig = Signature::from_bytes(&sig);
        trusted.verify_strict(&signing_message(body), &sig).map_err(|_| Error::Signature)?;
        let m = Manifest::decode_body(body)?;
        if m.publisher != trusted.to_bytes() {
            return Err(Error::PublisherMismatch);
        }
        Ok(m)
    }
}
