//! Golden multi-chunk fixture: walk the stream with an independent decoder,
//! check every directory offset, padding, and pin the chunk ids.

mod common;
use common::*;
use index_format::*;
use sha2::{Digest, Sha256};

/// Unicode version the golden fixture was recorded with (Rust 1.95.0 toolchain).
/// A different value means the tokenizer tables changed: see design.md.
const GOLDEN_UNICODE: (u8, u8, u8) = (17, 0, 0);
/// SHA-256 over the concatenated chunk roots of the fixture segment.
const GOLDEN_ROOTS: &str = "1892b6c20c1a7eadfed6d0124ad73330149afbf025c0d3bfc108786450445fd4";

fn fixture() -> Vec<Entry> {
    // 17,888 entries: chosen so the directory crosses a chunk boundary.
    fixture_n(17_888)
}

fn fixture_n(n: u64) -> Vec<Entry> {
    let mut out = Vec::new();
    for i in 0..n {
        let id = format!("g{i:06}");
        if i == 5 {
            out.push(Entry::Tombstone(id));
            continue;
        }
        // "common" appears in every title: its posting list exceeds one 16 KiB chunk.
        let extra = if i % 3 == 0 { "ünïcödé" } else { "" };
        let title = format!("common w{} Größe {} t{}", i % 97, extra, i);
        out.push(Entry::Live(rec(&id, &title, i)));
    }
    out
}

struct R<'a> {
    b: &'a [u8],
    p: usize,
}

impl R<'_> {
    fn u8(&mut self) -> u8 {
        self.p += 1;
        self.b[self.p - 1]
    }
    fn v(&mut self) -> u64 {
        let (mut x, mut s) = (0u64, 0);
        loop {
            let b = self.u8();
            x |= ((b & 0x7f) as u64) << s;
            if b & 0x80 == 0 {
                return x;
            }
            s += 7;
        }
    }
    fn s(&mut self) -> String {
        let n = self.v() as usize;
        self.p += n;
        String::from_utf8(self.b[self.p - n..self.p].to_vec()).unwrap()
    }
    fn take(&mut self, n: usize) -> &[u8] {
        self.p += n;
        &self.b[self.p - n..self.p]
    }
}

#[test]
fn unicode_version_is_pinned() {
    assert_eq!(TOKENIZER_UNICODE_VERSION, GOLDEN_UNICODE, "tokenizer tables changed; see design.md");
}

#[test]
fn golden_layout() {
    let mut store = MemStore::new();
    let segs = build(&mut store, 1, fixture());
    assert_eq!(segs.len(), 1);
    let d = &segs[0];
    let stream: Vec<u8> = d.chunks.iter().flat_map(|c| store.get(&c.root).unwrap().to_vec()).collect();
    assert_eq!(stream.len() as u64, d.chunks.len() as u64 * CS as u64);
    assert!(stream[d.stream_len as usize..].iter().all(|&b| b == 0), "final padding is zero");

    // Directory, decoded independently.
    let mut r = R { b: &stream, p: d.dir_offset as usize };
    assert_eq!(r.take(4), b"IXSD");
    assert_eq!(r.u8(), 1);
    assert_eq!(r.v(), d.record_count as u64);
    let mut blocks: Vec<(String, u64, u64, u8)> = Vec::new(); // key, off, len, section
    let n = r.v();
    let mut ords = Vec::new();
    for _ in 0..n {
        let k = r.s();
        ords.push(r.v());
        blocks.push((k, r.v(), r.v(), 0));
    }
    let n = r.v();
    for _ in 0..n {
        let k = format!("{:?}", r.take(8));
        blocks.push((k, r.v(), r.v(), 1));
    }
    let n = r.v();
    for _ in 0..n {
        let k = r.s();
        blocks.push((k, r.v(), r.v(), 2));
    }
    assert_eq!(r.p as u64, d.stream_len, "directory ends the stream");

    let cs = CS as u64;
    let crosses = |off: u64, len: u64| off / cs != (off + len - 1) / cs;
    assert!(crosses(d.dir_offset, d.dir_len), "fixture directory must cross a chunk boundary");
    let mut oversized = 0;
    let mut end = 0u64;
    for (i, (key, off, len, sec)) in blocks.iter().enumerate() {
        // Gap before the block is zero padding, and only pads to a boundary.
        assert!(stream[end as usize..*off as usize].iter().all(|&b| b == 0));
        if *off > end {
            assert_eq!(off % cs, 0, "padding only up to a chunk boundary");
        }
        let mut b = R { b: &stream, p: *off as usize };
        assert_eq!(b.u8(), 0, "codec");
        let count = u32::from_le_bytes(b.take(4).try_into().unwrap());
        assert!(count >= 1);
        match sec {
            0 => {
                let _kind = b.u8();
                assert_eq!(&b.s(), key, "record fence key = first identifier");
                let _ = ords[i];
            }
            1 => assert_eq!(&format!("{:?}", b.take(8)), key),
            _ => assert_eq!(&b.s(), key, "term fence key = first term"),
        }
        if *len > cs {
            oversized += 1;
            assert_eq!(off % cs, 0, "oversized block starts on a boundary");
            assert_eq!(count, 1);
        } else {
            assert!(!crosses(*off, *len), "a block that fits never straddles");
        }
        end = off + len;
    }
    assert!(stream[end as usize..d.dir_offset as usize].iter().all(|&b| b == 0) && end <= d.dir_offset);
    assert!(oversized >= 1, "the 'common' term is oversized");
    assert!(blocks.iter().any(|(k, ..)| k == "common"));

    // Tombstone occupies an ordinal and appears in no secondary index.
    let (m, _) = publish(&manifest(segs.clone()));
    let ix = Index::open(m, &store);
    assert_eq!(ix.get("g000005").unwrap(), None);
    assert_eq!(ix.get("g000006").unwrap().unwrap().identifier, "g000006");
    assert!(ix.find_by_infohash(&hash_of(5)).unwrap().is_empty());
    assert_eq!(ix.search_title("common", 3).unwrap().len(), 3);
    assert_eq!(ids(&ix.search_title("GRÖSSE t5", 10).unwrap()), Vec::<&str>::new(), "ß≠ss: no normalization");
    assert_eq!(ids(&ix.search_title("größe T6", 10).unwrap()), vec!["g000006"]);

    // Pinned chunk ids.
    let mut h = Sha256::new();
    for c in &d.chunks {
        h.update(c.root.0);
    }
    let got: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    println!("golden roots digest: {got} ({} chunks)", d.chunks.len());
    assert_eq!(got, GOLDEN_ROOTS);
}
