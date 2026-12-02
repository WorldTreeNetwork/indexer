//! Delta, visibility, query and compaction semantics (spec: Delta updates and
//! lineage; Point and title lookups).

mod common;
use common::*;
use index_format::*;

fn ix_of(store: &MemStore, segs: Vec<SegmentDesc>) -> Index<&MemStore> {
    let (m, _) = publish(&manifest(segs));
    Index::open(m, store)
}

fn base_and_delta() -> (MemStore, Vec<SegmentDesc>) {
    let mut s = MemStore::new();
    let a = rec("a", "red fox", 1);
    let b = rec("b", "brown fox", 2);
    let c = rec("c", "red hen", 3);
    let mut segs = build(&mut s, 1, live(vec![a, b, c]));
    let mut a2 = rec("a", "blue fox", 10);
    a2.size = 42;
    segs.extend(build(&mut s, 2, vec![Entry::Live(a2), Entry::Tombstone("b".into())]));
    (s, segs)
}

#[test]
fn upsert_changes_hash_and_title_and_delta_deletes() {
    let (s, segs) = base_and_delta();
    let ix = ix_of(&s, segs);
    let a = ix.get("a").unwrap().unwrap();
    assert_eq!((a.title.as_str(), a.size, a.infohash), ("blue fox", 42, hash_of(10)));
    assert_eq!(ix.get("b").unwrap(), None);
    assert!(ix.find_by_infohash(&hash_of(1)).unwrap().is_empty(), "old hash of A");
    assert!(ix.find_by_infohash(&hash_of(2)).unwrap().is_empty(), "deleted B");
    assert_eq!(ix.get_by_infohash(&hash_of(10)).unwrap().unwrap().identifier, "a");
    assert_eq!(ids(&ix.search_title("red", 10).unwrap()), vec!["c"], "A's old title gone");
    assert_eq!(ids(&ix.search_title("blue", 10).unwrap()), vec!["a"]);
    assert_eq!(ids(&ix.search_title("fox", 10).unwrap()), vec!["a"], "A once, B gone");
}

#[test]
fn delete_then_reinsert() {
    let (mut s, mut segs) = base_and_delta();
    segs.extend(build(&mut s, 3, live(vec![rec("b", "green owl", 20)])));
    let ix = ix_of(&s, segs);
    assert_eq!(ix.get("b").unwrap().unwrap().title, "green owl");
    assert_eq!(ix.get_by_infohash(&hash_of(20)).unwrap().unwrap().identifier, "b");
    assert!(ix.find_by_infohash(&hash_of(2)).unwrap().is_empty());
    assert_eq!(ids(&ix.search_title("owl", 10).unwrap()), vec!["b"]);
    assert!(ix.search_title("brown", 10).unwrap().is_empty());
}

#[test]
fn shadowed_first_result_under_limit() {
    let mut s = MemStore::new();
    let mut segs = build(&mut s, 1, live(vec![rec("a", "red fox", 1), rec("b", "red fox", 2), rec("c", "red fox", 3)]));
    segs.extend(build(&mut s, 2, vec![Entry::Tombstone("a".into())]));
    let ix = ix_of(&s, segs);
    assert_eq!(ids(&ix.search_title("red fox", 1).unwrap()), vec!["b"]);
    assert_eq!(ids(&ix.search_title("red fox", 10).unwrap()), vec!["b", "c"]);
}

#[test]
fn results_merge_across_segments_in_identifier_order() {
    let mut s = MemStore::new();
    let mut segs = build(&mut s, 1, live(vec![rec("a", "x y", 1), rec("c", "x y", 3)]));
    segs.extend(build(&mut s, 2, live(vec![rec("b", "x y", 2), rec("d", "x", 4)])));
    let ix = ix_of(&s, segs);
    assert_eq!(ids(&ix.search_title("y x", 10).unwrap()), vec!["a", "b", "c"]);
}

#[test]
fn duplicate_and_prefix_colliding_infohashes() {
    // 2000 records share the 8-byte prefix, so their index entries span
    // several 16 KiB infohash blocks (1365 entries per block). Two records at
    // the end share the full target hash.
    let mut target = [0xab; 20];
    target[19] = 0x01;
    let mut recs = Vec::new();
    for i in 0..2000u32 {
        let mut h = [0xab; 20];
        h[8..12].copy_from_slice(&i.to_be_bytes());
        h[19] = 0x02;
        let mut r = rec(&format!("p{i:05}"), "t", i as u64);
        r.infohash = h;
        recs.push(r);
    }
    for id in ["zz1", "zz2"] {
        let mut r = rec(id, "t", 0);
        r.infohash = target;
        recs.push(r);
    }
    let mut s = MemStore::new();
    let segs = build(&mut s, 1, live(recs));
    let ix = ix_of(&s, segs);
    assert_eq!(ids(&ix.find_by_infohash(&target).unwrap()), vec!["zz1", "zz2"]);
    assert_eq!(ix.get_by_infohash(&target).unwrap().unwrap().identifier, "zz1");
    let mut other = [0xab; 20];
    other[8..12].copy_from_slice(&1500u32.to_be_bytes());
    other[19] = 0x02;
    assert_eq!(ids(&ix.find_by_infohash(&other).unwrap()), vec!["p01500"]);
}

#[test]
fn long_multibyte_and_empty_queries() {
    let long = "x".repeat(100);
    let mut s = MemStore::new();
    let segs = build(
        &mut s,
        1,
        live(vec![
            rec("a", &format!("{long} end"), 1),
            rec("b", "Ärger über STRASSE", 2),
            rec("c", "ΑΘΗΝΑ", 3),
        ]),
    );
    let ix = ix_of(&s, segs);
    assert_eq!(ids(&ix.search_title(&long.to_uppercase(), 10).unwrap()), vec!["a"]);
    assert_eq!(ids(&ix.search_title("ärger ÜBER", 10).unwrap()), vec!["b"]);
    assert_eq!(ids(&ix.search_title("αθηνα", 10).unwrap()), vec!["c"]);
    assert!(ix.search_title("-- !! ,", 10).unwrap().is_empty());
    assert!(ix.search_title("", 10).unwrap().is_empty());
    assert!(ix.search_title("end", 0).unwrap().is_empty());
}

fn answers(ix: &Index<&MemStore>, ids_: &[&str], hashes: &[[u8; 20]], queries: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for id in ids_ {
        out.push(format!("{:?}", ix.get(id).unwrap()));
    }
    for h in hashes {
        out.push(format!("{:?}", ix.find_by_infohash(h).unwrap()));
    }
    for q in queries {
        out.push(format!("{:?}", ix.search_title(q, 100).unwrap()));
    }
    out
}

#[test]
fn compaction_ranges_and_equivalence() {
    // seq 1: a, b, c ; seq 2: d, a' ; seq 3: tombstones b, updates a again.
    let mut s = MemStore::new();
    let mut segs = build(&mut s, 1, live(vec![rec("a", "red fox", 1), rec("b", "brown fox", 2), rec("c", "red hen", 3)]));
    segs.extend(build(&mut s, 2, live(vec![rec("a", "pink fox", 4), rec("d", "red owl", 5)])));
    segs.extend(build(&mut s, 3, vec![Entry::Live(rec("a", "blue fox", 6)), Entry::Tombstone("b".into())]));
    let (m, _) = publish(&manifest(segs.clone()));
    let ix = Index::open(m.clone(), &s);
    let q_ids = ["a", "b", "c", "d", "e"];
    let q_hashes: Vec<[u8; 20]> = (1..=6).map(hash_of).collect();
    let q_titles = ["fox", "red", "pink", "blue", "brown", "owl hen"];
    let before = answers(&ix, &q_ids, &q_hashes, &q_titles);

    // Mid-list run (seq 2 only) is rejected: a replacement above seq 3 would resurrect.
    let mut sink = MemStore::new();
    assert!(matches!(compact(&ix, 1..2, cfg(), 4, &mut sink), Err(Error::CompactionRange(_))));
    assert!(matches!(compact(&ix, 0..1, cfg(), 4, &mut sink), Err(Error::CompactionRange(_))));
    assert!(matches!(compact(&ix, 3..3, cfg(), 4, &mut sink), Err(Error::CompactionRange(_))));
    // First seq must exceed every existing seq.
    assert!(matches!(compact(&ix, 1..3, cfg(), 3, &mut sink), Err(Error::CompactionRange(_))));

    // Suffix run seqs 2..3 -> [1, 4]; B's tombstone kept because seq 1 holds B.
    let mut s2 = s.clone();
    let repl = compact(&ix, 1..3, cfg(), 4, &mut s2).unwrap();
    assert_eq!(repl.iter().map(|d| d.seq).collect::<Vec<_>>(), vec![4]);
    assert_eq!(repl[0].record_count, 3, "a (newest), b tombstone, d");
    let mut child_segs = segs[..1].to_vec();
    child_segs.extend(repl);
    let ix2 = ix_of(&s2, child_segs);
    assert_eq!(answers(&ix2, &q_ids, &q_hashes, &q_titles), before);

    // Full compaction -> [4] with no tombstones.
    let mut s3 = MemStore::new();
    let full = compact(&ix, 0..3, cfg(), 4, &mut s3).unwrap();
    assert_eq!(full.len(), 1);
    assert_eq!(full[0].record_count, 3, "a, c, d; b dropped");
    let ix3 = ix_of(&s3, full);
    assert_eq!(answers(&ix3, &q_ids, &q_hashes, &q_titles), before);

    // Full compaction over the entry cap cuts several segments with ascending seqs.
    let mut s4 = MemStore::new();
    let small = BuildConfig { chunk_size: CS, max_entries: 2 };
    let cut = compact(&ix, 0..3, small, 10, &mut s4).unwrap();
    assert_eq!(cut.iter().map(|d| d.seq).collect::<Vec<_>>(), vec![10, 11]);
    let ix4 = ix_of(&s4, cut);
    assert_eq!(answers(&ix4, &q_ids, &q_hashes, &q_titles), before);
}

#[test]
fn large_compaction_equivalence() {
    let mut s = MemStore::new();
    let recs = sample(2000);
    let mut segs = build(&mut s, 1, live(recs.clone()));
    // Delta: update every 10th, delete every 15th.
    let mut delta = Vec::new();
    for (i, r) in recs.iter().enumerate() {
        if i % 15 == 0 {
            delta.push(Entry::Tombstone(r.identifier.clone()));
        } else if i % 10 == 0 {
            delta.push(Entry::Live(rec(&r.identifier, "updated comet", 100_000 + i as u64)));
        }
    }
    segs.extend(build(&mut s, 2, delta));
    let (m, _) = publish(&manifest(segs));
    let ix = Index::open(m, &s);
    let mut s2 = MemStore::new();
    let full = compact(&ix, 0..2, cfg(), 3, &mut s2).unwrap();
    let ix2 = ix_of(&s2, full);
    for q in ["comet", "red fox", "updated", "river night"] {
        assert_eq!(ix.search_title(q, 5000).unwrap(), ix2.search_title(q, 5000).unwrap(), "{q}");
    }
    for r in recs.iter().step_by(7) {
        assert_eq!(ix.get(&r.identifier).unwrap(), ix2.get(&r.identifier).unwrap());
        assert_eq!(ix.find_by_infohash(&r.infohash).unwrap(), ix2.find_by_infohash(&r.infohash).unwrap());
    }
    assert_eq!(ix.get("item000015").unwrap(), None);
    assert_eq!(ix.get("item000010").unwrap().unwrap().title, "updated comet");
}
