//! Acceptance (indexer-7kz.1): build segments from sample records, verify every
//! chunk against the signed manifest, answer point and title lookups.

mod common;
use common::*;
use index_format::*;

#[test]
fn round_trip_build_verify_lookup() {
    let records = sample(3000);
    let mut store = MemStore::new();
    let segs = build(&mut store, 1, live(records.clone()));
    assert_eq!(segs.len(), 1);
    assert!(segs[0].chunks.len() > 10, "sample spans many chunks");

    // Sign, serialize, verify with the trusted key.
    let (m, _id) = publish(&manifest(segs));

    // Every chunk the manifest lists is present and verifies (length, root, sha1).
    let mut n = 0;
    for r in m.chunk_refs() {
        let bytes = store.get(&r.root).expect("chunk present");
        verify_chunk(r, m.chunk_size, &bytes).unwrap();
        assert_eq!(bytes.len(), CS as usize);
        n += 1;
    }
    assert_eq!(n, m.segments[0].chunks.len());

    let ix = Index::open(m, &store);

    // Point lookups by identifier and infohash, for every record.
    for r in &records {
        assert_eq!(ix.get(&r.identifier).unwrap().as_ref(), Some(r));
        assert_eq!(ix.get_by_infohash(&r.infohash).unwrap().as_ref(), Some(r));
    }
    assert_eq!(ix.get("item999999").unwrap(), None);
    assert_eq!(ix.get("").unwrap(), None);
    assert!(ix.find_by_infohash(&[0xee; 20]).unwrap().is_empty());

    // Title lookups: every result contains both words, and none are missed.
    let got = ix.search_title("Red FOX", 10_000).unwrap();
    let want: Vec<&Record> = records
        .iter()
        .filter(|r| {
            let t = tokenize(&r.title);
            t.contains(&"red".to_owned()) && t.contains(&"fox".to_owned())
        })
        .collect();
    assert!(!want.is_empty());
    assert_eq!(got.iter().collect::<Vec<_>>(), want);
    // Identifier order and limit.
    let first3 = ix.search_title("red fox", 3).unwrap();
    assert_eq!(first3, got[..3].to_vec());
    // Unique token from a title.
    assert_eq!(ix.search_title("no1234", 10).unwrap(), vec![records[1234].clone()]);
    assert!(ix.search_title("nonexistentword", 10).unwrap().is_empty());
}

#[test]
fn identical_input_builds_identical_segments() {
    let mut a = MemStore::new();
    let mut b = MemStore::new();
    let sa = build(&mut a, 1, live(sample(1500)));
    let sb = build(&mut b, 1, live(sample(1500)));
    assert_eq!(sa, sb);
}

#[test]
fn segments_are_cut_at_max_entries() {
    let mut store = MemStore::new();
    let cfg = BuildConfig { chunk_size: CS, max_entries: 400 };
    let records = sample(1000);
    let segs = build_segments(cfg, 10, live(records.clone()), &mut store).unwrap();
    assert_eq!(segs.iter().map(|s| s.record_count).collect::<Vec<_>>(), vec![400, 400, 200]);
    assert_eq!(segs.iter().map(|s| s.seq).collect::<Vec<_>>(), vec![10, 11, 12]);
    for w in segs.windows(2) {
        assert!(w[0].max_id < w[1].min_id, "disjoint ascending ranges");
    }
    let (m, _) = publish(&manifest(segs));
    let ix = Index::open(m, &store);
    for r in records.iter().step_by(37) {
        assert_eq!(ix.get(&r.identifier).unwrap().as_ref(), Some(r));
        assert_eq!(ix.get_by_infohash(&r.infohash).unwrap().as_ref(), Some(r));
    }
    let got = ix.search_title("red fox", 1000).unwrap();
    assert!(got.windows(2).all(|w| w[0].identifier < w[1].identifier));
    let want = records
        .iter()
        .filter(|r| {
            let t = tokenize(&r.title);
            t.contains(&"red".to_owned()) && t.contains(&"fox".to_owned())
        })
        .count();
    assert_eq!(got.len(), want);
}

#[cfg(feature = "fs")]
#[test]
fn fs_store_round_trip() {
    let dir = std::env::temp_dir().join(format!("index-format-fs-{}", std::process::id()));
    let mut fs = FsStore::open(&dir).unwrap();
    let records = sample(500);
    let segs = build_segments(cfg(), 1, live(records.clone()), &mut fs).unwrap();
    let (m, _) = publish(&manifest(segs));
    let ix = Index::open(m, &fs);
    assert_eq!(ix.get("item000321").unwrap().as_ref(), Some(&records[321]));
    let missing = ChunkId([9; 32]);
    assert_eq!(fs.chunk(&missing).unwrap_err(), Error::MissingChunk(missing));
    std::fs::remove_dir_all(dir).unwrap();
}
