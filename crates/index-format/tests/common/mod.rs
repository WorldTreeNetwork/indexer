#![allow(dead_code)]

use index_format::*;

pub const CS: u32 = 16 * 1024;

pub fn cfg() -> BuildConfig {
    BuildConfig { chunk_size: CS, max_entries: 1_000_000 }
}

pub fn key() -> SigningKey {
    SigningKey::from_bytes(&[7u8; 32])
}

pub fn hash_of(n: u64) -> [u8; 20] {
    let mut h = [0u8; 20];
    let d = index_format::chunk::sha1(&n.to_le_bytes());
    h.copy_from_slice(&d);
    h
}

pub fn rec(id: &str, title: &str, n: u64) -> Record {
    Record {
        identifier: id.to_owned(),
        infohash: hash_of(n),
        title: title.to_owned(),
        size: 1000 + n,
        mediatype: ["movies", "texts", "audio"][(n % 3) as usize].to_owned(),
        collections: vec!["opensource".to_owned(), format!("coll{}", n % 7)],
    }
}

const WORDS: &[&str] = &[
    "red", "fox", "river", "night", "archive", "prelinger", "jazz", "radio", "lecture", "map",
    "film", "voyage", "city", "garden", "letters", "atlas", "comet", "harbor", "signal", "ember",
];

/// Deterministic sample records, sorted by identifier.
pub fn sample(n: u64) -> Vec<Record> {
    (0..n)
        .map(|i| {
            let t = format!(
                "{} {} {} no{}",
                WORDS[(i % 20) as usize],
                WORDS[((i / 20) % 20) as usize],
                WORDS[((i * 7 + 3) % 20) as usize],
                i
            );
            rec(&format!("item{:06}", i), &t, i)
        })
        .collect()
}

/// Build `entries` as a run of segments starting at `first_seq` into `store`.
pub fn build(store: &mut MemStore, first_seq: u64, entries: Vec<Entry>) -> Vec<SegmentDesc> {
    build_segments(cfg(), first_seq, entries, store).unwrap()
}

pub fn live(rs: Vec<Record>) -> Vec<Entry> {
    rs.into_iter().map(Entry::Live).collect()
}

/// Sign, serialize, parse and verify: the manifest a reader would hold.
pub fn publish(m: &Manifest) -> (Manifest, ManifestId) {
    let signed = m.sign(&key()).unwrap();
    let parsed = SignedManifest::from_bytes(signed.to_bytes()).unwrap();
    (parsed.verify(&key().verifying_key()).unwrap(), parsed.id())
}

pub fn manifest(segments: Vec<SegmentDesc>) -> Manifest {
    let mut m = Manifest::genesis(key().verifying_key().to_bytes(), CS, 1_764_547_200);
    m.segments = segments;
    m
}

pub fn ids(rs: &[Record]) -> Vec<&str> {
    rs.iter().map(|r| r.identifier.as_str()).collect()
}
