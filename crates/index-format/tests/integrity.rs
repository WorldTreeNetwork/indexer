//! Malformed input, signatures, chunk verification, lineage, sparse reads,
//! builder streaming and torrent layout.

mod common;
use common::*;
use index_format::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

fn signed_sample() -> (MemStore, SignedManifest) {
    let mut s = MemStore::new();
    let segs = build(&mut s, 1, live(sample(800)));
    let signed = manifest(segs).sign(&key()).unwrap();
    (s, signed)
}

fn put_v(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

/// Re-envelope a body with a given (possibly invalid) signature.
fn envelope(len_bytes: &[u8], body: &[u8], sig: &[u8]) -> Vec<u8> {
    let mut b = b"IXSM".to_vec();
    b.extend_from_slice(len_bytes);
    b.extend_from_slice(body);
    b.extend_from_slice(sig);
    b
}

fn split(bytes: &[u8]) -> (Vec<u8>, Vec<u8>) {
    // Assumes a canonical envelope (as produced by sign).
    let mut i = 4;
    let mut n = 0u64;
    let mut shift = 0;
    loop {
        let b = bytes[i];
        n |= ((b & 0x7f) as u64) << shift;
        i += 1;
        if b & 0x80 == 0 {
            break;
        }
        shift += 7;
    }
    let body = bytes[i..i + n as usize].to_vec();
    let sig = bytes[i + n as usize..].to_vec();
    (body, sig)
}

fn sign_raw(body: &[u8]) -> Vec<u8> {
    use ed25519_dalek::Signer;
    let mut msg = b"index-format/manifest/v1\0".to_vec();
    msg.extend_from_slice(body);
    let sig = key().sign(&msg).to_bytes();
    let mut len = Vec::new();
    put_v(&mut len, body.len() as u64);
    envelope(&len, body, &sig)
}

#[test]
fn verify_with_trusted_key_round_trips() {
    let (_, signed) = signed_sample();
    let m = signed.verify(&key().verifying_key()).unwrap();
    let again = m.sign(&key()).unwrap();
    assert_eq!(again, signed, "canonical: re-signing yields identical bytes");
    assert_eq!(again.id(), signed.id());
}

#[test]
fn wrong_key_altered_body_non_canonical_envelope_trailing_bytes() {
    let (_, signed) = signed_sample();
    let good = signed.to_bytes();
    let other = SigningKey::from_bytes(&[8u8; 32]).verifying_key();
    assert_eq!(signed.verify(&other).unwrap_err(), Error::Signature);

    let mut altered = good.clone();
    let mid = altered.len() / 2;
    altered[mid] ^= 1;
    let v = SignedManifest::from_bytes(altered).and_then(|s| s.verify(&key().verifying_key()));
    assert!(v.is_err());

    // Re-encode the length prefix in a longer form: same body, same signature.
    let (body, sig) = split(&good);
    let mut len = Vec::new();
    put_v(&mut len, body.len() as u64);
    let last = len.len() - 1;
    len[last] |= 0x80;
    len.push(0x00);
    assert!(SignedManifest::from_bytes(envelope(&len, &body, &sig)).is_err());

    let mut trailing = good.clone();
    trailing.push(0);
    assert!(SignedManifest::from_bytes(trailing).is_err());
    assert!(SignedManifest::from_bytes(good[..good.len() - 1].to_vec()).is_err());
    assert!(SignedManifest::from_bytes(b"IXSM".to_vec()).is_err());
}

#[test]
fn signed_by_trusted_key_but_wrong_embedded_publisher() {
    let mut m = manifest(vec![]);
    m.publisher = SigningKey::from_bytes(&[9u8; 32]).verifying_key().to_bytes();
    assert_eq!(m.sign(&key()).unwrap_err(), Error::PublisherMismatch);
    // Forge: body names another publisher, signed by the trusted key.
    let forged = SignedManifest::from_bytes(sign_raw(&body_of(&m))).unwrap();
    assert_eq!(forged.verify(&key().verifying_key()).unwrap_err(), Error::PublisherMismatch);
}

fn body_of(m: &Manifest) -> Vec<u8> {
    // Build a body by signing with a matching key, then extract it.
    let k = SigningKey::from_bytes(&[9u8; 32]);
    split(&m.sign(&k).unwrap().to_bytes()).0
}

/// Body for a manifest with one segment whose fields we control.
fn raw_body(chunk_size: u64, seqs: &[u64], stream_len: u64, nchunks: u64) -> Vec<u8> {
    let mut b = b"IXMF".to_vec();
    b.push(1);
    b.extend_from_slice(&key().verifying_key().to_bytes());
    put_v(&mut b, 1); // sequence
    b.push(0); // no parent
    put_v(&mut b, 0); // created
    put_v(&mut b, chunk_size);
    put_v(&mut b, seqs.len() as u64);
    for &seq in seqs {
        put_v(&mut b, seq);
        for s in ["a", "b"] {
            put_v(&mut b, 1);
            b.extend_from_slice(s.as_bytes());
        }
        put_v(&mut b, 1); // record_count
        put_v(&mut b, stream_len);
        put_v(&mut b, stream_len - 10);
        put_v(&mut b, 10);
        put_v(&mut b, nchunks);
        for _ in 0..nchunks {
            b.extend_from_slice(&[1u8; 52]);
        }
    }
    b
}

#[test]
fn malformed_bodies_are_rejected() {
    let verify = |body: &[u8]| SignedManifest::from_bytes(sign_raw(body)).and_then(|s| s.verify(&key().verifying_key()));
    // Control: well-formed.
    verify(&raw_body(16384, &[1, 2], 100, 1)).unwrap();
    // Chunk size out of range / not a power of two.
    assert!(verify(&raw_body(8192, &[1], 100, 1)).is_err());
    assert!(verify(&raw_body(1 << 25, &[1], 100, 1)).is_err());
    assert!(verify(&raw_body(3 * 16384, &[1], 100, 1)).is_err());
    // Chunk count does not cover the stream.
    assert!(verify(&raw_body(16384, &[1], 20000, 1)).is_err());
    assert!(verify(&raw_body(16384, &[1], 100, 2)).is_err());
    // Seqs not strictly ascending.
    assert!(verify(&raw_body(16384, &[2, 2], 100, 1)).is_err());
    assert!(verify(&raw_body(16384, &[3, 2], 100, 1)).is_err());
    // Trailing byte in body.
    let mut t = raw_body(16384, &[1], 100, 1);
    t.push(0);
    assert!(verify(&t).is_err());
    // Huge counts must fail without allocating: segment count 2^60.
    let mut huge = raw_body(16384, &[], 100, 1);
    huge.truncate(huge.len() - 1);
    put_v(&mut huge, 1 << 60);
    assert!(verify(&huge).is_err());
    // Overlong varint for the sequence field (0x81 0x00 instead of 0x01).
    let mut ol = raw_body(16384, &[1], 100, 1);
    let at = 4 + 1 + 32;
    ol.splice(at..at + 1, [0x81, 0x00]);
    assert!(verify(&ol).is_err());
    // Overflowing varint.
    let mut of = raw_body(16384, &[1], 100, 1);
    of.splice(at..at + 1, [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f]);
    assert!(verify(&of).is_err());
}

/// A store whose bytes can be tampered with.
fn tampered(mut s: MemStore, m: &Manifest, f: impl Fn(&mut Vec<u8>)) -> MemStore {
    let r = m.segments[0].chunks[0];
    let mut b = s.get(&r.root).unwrap().to_vec();
    f(&mut b);
    s.insert(r.root, b);
    s
}

#[test]
fn tampered_or_wrong_length_chunk_is_rejected() {
    let (s, signed) = signed_sample();
    let m = signed.verify(&key().verifying_key()).unwrap();
    let first = m.segments[0].chunks[0].root;
    for bad in [
        tampered(s.clone(), &m, |b| b[100] ^= 0xff),
        tampered(s.clone(), &m, |b| b.truncate(b.len() - 1)),
        tampered(s.clone(), &m, |b| b.push(0)),
    ] {
        let ix = Index::open(m.clone(), &bad);
        // item000000 lives in the first chunk.
        assert_eq!(ix.get("item000000").unwrap_err(), Error::ChunkMismatch(first));
    }
    // An id the manifest does not list is refused by the verifying source.
    let vs = VerifyingSource::new(&s, &m);
    assert!(matches!(vs.chunk(&ChunkId([3; 32])), Err(Error::ChunkMismatch(_))));
}

#[test]
fn unknown_codec_is_rejected() {
    // Build a segment, then flip the first record block's codec byte and
    // re-publish with corrected hashes, so only the codec is wrong.
    let mut s = MemStore::new();
    let mut segs = build(&mut s, 1, live(sample(50)));
    let r = segs[0].chunks[0];
    let mut b = s.get(&r.root).unwrap().to_vec();
    assert_eq!(b[0], 0, "first block starts at offset 0 with codec 0");
    b[0] = 7;
    let nr = ChunkRef::of(&b);
    s.insert(nr.root, b);
    segs[0].chunks[0] = nr;
    let (m, _) = publish(&manifest(segs));
    let ix = Index::open(m, &s);
    assert_eq!(ix.get("item000001").unwrap_err(), Error::UnsupportedCodec(7));
}

#[test]
fn lineage_check_successor_and_missing_chunks() {
    let mut s = MemStore::new();
    let base = build(&mut s, 1, live(sample(600)));
    let (parent, pid) = publish(&manifest(base.clone()));

    // Append: one delta segment.
    let delta = build(&mut s, 2, live(vec![rec("zzz", "new item", 9)]));
    let mut segs = base.clone();
    segs.extend(delta.clone());
    let child = parent.successor(pid, segs, 1_764_633_600);
    let (child, _) = publish(&child);
    assert_eq!(child.check_successor(&parent, &pid).unwrap(), Transition::Append);
    assert!(child.is_newer_than(&parent) && !parent.is_newer_than(&child));
    let missing = child.missing_chunks(&parent);
    assert_eq!(missing, delta[0].chunks, "exactly the delta's chunks");
    assert!(parent.missing_chunks(&child).is_empty());
    assert!(child.missing_chunks(&child).is_empty());

    // Rewrite: full compaction.
    let ix = Index::open(child.clone(), &s);
    let mut s2 = MemStore::new();
    let (_, cid) = publish(&child);
    let full = compact(&ix, 0..2, cfg(), 3, &mut s2).unwrap();
    let rewritten = child.successor(cid, full, 1_764_720_000);
    assert_eq!(rewritten.check_successor(&child, &cid).unwrap(), Transition::Rewrite);
    // Missing chunks are distinct even when a chunk repeats.
    let mut dup = rewritten.clone();
    let again = dup.segments[0].clone();
    let mut again = again;
    again.seq = 99;
    dup.segments.push(again);
    let mut seen = std::collections::HashSet::new();
    assert!(dup.missing_chunks(&parent).iter().all(|r| seen.insert(r.root)));

    // Failures.
    let wrong_parent = Manifest { parent: Some([0; 32]), ..rewritten.clone() };
    assert!(wrong_parent.check_successor(&child, &cid).is_err());
    let stale = Manifest { sequence: child.sequence, ..rewritten.clone() };
    assert!(stale.check_successor(&child, &cid).is_err());
    let other_cs = Manifest { chunk_size: CS * 2, ..rewritten.clone() };
    assert!(other_cs.check_successor(&child, &cid).is_err());
    let other_pub = Manifest { publisher: [5; 32], ..rewritten.clone() };
    assert!(other_pub.check_successor(&child, &cid).is_err());
}

/// A sparse source: starts empty, counts fetches.
struct Sparse {
    have: Mutex<MemStore>,
    fetched: AtomicUsize,
}

impl ChunkSource for Sparse {
    fn chunk(&self, id: &ChunkId) -> Result<Arc<[u8]>> {
        self.have.lock().unwrap().chunk(id)
    }
}

fn with_fetch<T>(sp: &Sparse, full: &MemStore, mut f: impl FnMut() -> Result<T>) -> T {
    loop {
        match f() {
            Ok(v) => return v,
            Err(Error::MissingChunk(id)) => {
                let b = full.get(&id).expect("publisher has every chunk");
                sp.have.lock().unwrap().insert(id, b);
                sp.fetched.fetch_add(1, Ordering::SeqCst);
            }
            Err(e) => panic!("unexpected {e}"),
        }
    }
}

#[test]
fn sparse_fetch_and_retry() {
    let mut full = MemStore::new();
    let recs = sample(4000);
    let cfg = BuildConfig { chunk_size: CS, max_entries: 1000 };
    let segs = build_segments(cfg, 1, live(recs.clone()), &mut full).unwrap();
    let (m, _) = publish(&manifest(segs));
    let total = m.chunk_refs().count();
    let sp = Sparse { have: Mutex::new(MemStore::new()), fetched: AtomicUsize::new(0) };
    let ix = Index::open(m, &sp);
    let got = with_fetch(&sp, &full, || ix.get("item002345"));
    assert_eq!(got.as_ref(), Some(&recs[2345]));
    let n = sp.fetched.load(Ordering::SeqCst);
    assert!(n <= 3 && n * 10 < total, "fetched {n} of {total}");
    let by_hash = with_fetch(&sp, &full, || ix.get_by_infohash(&recs[17].infohash));
    assert_eq!(by_hash.as_ref(), Some(&recs[17]));
    assert!(sp.fetched.load(Ordering::SeqCst) * 2 < total);
    // A corrupt fetched chunk is an error, never "not found".
    let ix2 = Index::open(ix.manifest().clone(), &sp).with_cache_capacity(0);
    let id = ix2.manifest().segments[2].chunks[0].root;
    sp.have.lock().unwrap().insert(id, vec![0u8; CS as usize]);
    assert_eq!(ix2.get("item002001").unwrap_err(), Error::ChunkMismatch(id));
}

/// Sink that records how many chunks arrived and can fail on the Nth.
struct CountingSink {
    n: usize,
    fail_at: Option<usize>,
}

impl ChunkSink for CountingSink {
    fn put(&mut self, _r: &ChunkRef, _b: Vec<u8>) -> Result<()> {
        self.n += 1;
        if Some(self.n) == self.fail_at {
            return Err(Error::Sink("disk full".into()));
        }
        Ok(())
    }
}

#[test]
fn chunks_are_emitted_before_finish() {
    let mut sink = CountingSink { n: 0, fail_at: None };
    let mut b = SegmentBuilder::new(cfg(), 1, &mut sink).unwrap();
    for r in sample(500) {
        b.push(Entry::Live(r)).unwrap();
    }
    assert!(b.emitted_chunks() >= 2);
    let emitted = b.emitted_chunks();
    let d = b.finish().unwrap().unwrap();
    assert!(d.chunks.len() > emitted);
    assert!(sink.n >= emitted);
}

#[test]
fn sink_failure_poisons_builder() {
    let mut sink = CountingSink { n: 0, fail_at: Some(2) };
    let mut b = SegmentBuilder::new(cfg(), 1, &mut sink).unwrap();
    let mut err = None;
    for r in sample(500) {
        if let Err(e) = b.push(Entry::Live(r)) {
            err = Some(e);
            break;
        }
    }
    assert_eq!(err, Some(Error::Sink("disk full".into())));
    assert_eq!(b.push(Entry::Live(rec("zzz", "t", 1))).unwrap_err(), Error::Poisoned);
    assert_eq!(b.finish().unwrap_err(), Error::Poisoned);
}

#[test]
fn builder_input_errors() {
    let mut s = MemStore::new();
    let mut b = SegmentBuilder::new(cfg(), 1, &mut s).unwrap();
    b.push(Entry::Live(rec("b", "t", 1))).unwrap();
    assert!(matches!(b.push(Entry::Live(rec("a", "t", 2))), Err(Error::Build(_))));
    assert!(b.finish().is_err(), "no descriptor after an input error");

    let mut b = SegmentBuilder::new(cfg(), 1, &mut s).unwrap();
    b.push(Entry::Live(rec("a", "t", 1))).unwrap();
    assert!(matches!(b.push(Entry::Live(rec("a", "t", 1))), Err(Error::Build(_))), "duplicate");

    let mut b = SegmentBuilder::new(cfg(), 1, &mut s).unwrap();
    let big = rec("a", &"w ".repeat(CS as usize), 1);
    assert!(matches!(b.push(Entry::Live(big)), Err(Error::Build(_))), "oversized record");

    assert_eq!(SegmentBuilder::new(cfg(), 1, &mut s).unwrap().finish().unwrap(), None);
    assert!(build_segments(cfg(), 1, live(vec![rec("b", "t", 1), rec("a", "t", 2)]), &mut s).is_err());
    assert!(SegmentBuilder::new(BuildConfig { chunk_size: 1000, max_entries: 1 }, 1, &mut s).is_err());
}

#[test]
fn torrent_layout_order_and_hashes() {
    let mut s = MemStore::new();
    let cfg = BuildConfig { chunk_size: CS, max_entries: 300 };
    let mut segs = build_segments(cfg, 9, live(sample(900)), &mut s).unwrap();
    segs.extend(build(&mut s, 100, live(vec![rec("zzz", "t", 1)])));
    let (m, _) = publish(&manifest(segs));
    let files = torrent_layout(&m);
    let refs: Vec<ChunkRef> = m.chunk_refs().copied().collect();
    assert_eq!(files.len(), refs.len());
    let mut sorted = files.clone();
    sorted.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
    assert_eq!(sorted, files, "path byte order = manifest order");
    assert!(MANIFEST_PATH > files.last().unwrap().path.as_str());
    let mut concat = Vec::new();
    for (f, r) in files.iter().zip(&refs) {
        assert_eq!(f.length, CS as u64);
        assert_eq!((f.pieces_root, f.sha1), (r.root, r.sha1));
        let b = s.get(&r.root).unwrap();
        assert_eq!(chunk_root(&b), f.pieces_root);
        concat.extend_from_slice(&b);
    }
    // v1 pieces over the concatenation are exactly the chunk SHA-1s.
    let pieces: Vec<[u8; 20]> = concat.chunks(CS as usize).map(index_format::chunk::sha1).collect();
    assert_eq!(pieces, files.iter().map(|f| f.sha1).collect::<Vec<_>>());
    assert!(files[0].path.starts_with("s00000000000000000009/c0000000000"));
}
