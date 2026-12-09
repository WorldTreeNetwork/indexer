//! Public segment walk: hash-checked, same entries the builder stored.

mod common;

use std::sync::Arc;

use common::*;
use index_format::*;

fn walk<C: SegmentChunks>(mut it: SegmentEntries<'_, C>) -> Result<Vec<Entry>> {
    let mut out = Vec::new();
    while let Some(e) = it.next_entry()? {
        out.push(e);
    }
    Ok(out)
}

fn chunks<'a>(
    store: &'a MemStore,
    desc: &'a SegmentDesc,
) -> impl FnMut(usize) -> Result<Arc<[u8]>> + 'a {
    move |i| {
        let root = desc
            .chunks
            .get(i)
            .ok_or(Error::Decode("offset beyond segment"))?
            .root;
        store.chunk(&root)
    }
}

#[test]
fn walk_matches_built_entries_across_padding_and_spans() {
    let mut records = sample(800);
    for (i, r) in records.iter_mut().enumerate() {
        r.title.push_str(&"x".repeat((i * 37) % 3000));
    }
    let mut entries = live(records);
    let tomb_id = entries[10].identifier().to_owned();
    entries[10] = Entry::Tombstone(tomb_id.clone());

    let mut store = MemStore::new();
    let segs = build(&mut store, 1, entries.clone());
    assert!(segs[0].chunks.len() > 4, "long titles span and pad chunks");

    let got = walk(SegmentEntries::open(
        &segs[0],
        CS,
        FnChunks(chunks(&store, &segs[0])),
    ))
    .unwrap();
    assert_eq!(got, entries);

    // The fast path, after an explicit verify, yields the same entries.
    for r in &segs[0].chunks {
        verify_chunk(r, CS, &store.chunk(&r.root).unwrap()).unwrap();
    }
    let fast = walk(SegmentEntries::open_preverified(
        &segs[0],
        CS,
        FnChunks(chunks(&store, &segs[0])),
    ))
    .unwrap();
    assert_eq!(fast, entries);

    let (m, _) = publish(&manifest(segs));
    let ix = Index::open(m, store);
    assert!(ix.get(&tomb_id).unwrap().is_none());
    for e in &got {
        match e {
            Entry::Tombstone(id) => assert!(ix.get(id).unwrap().is_none()),
            Entry::Live(r) => assert_eq!(ix.get(&r.identifier).unwrap().as_ref(), Some(r)),
        }
    }
}

#[test]
fn walk_covers_every_segment_of_a_run() {
    let entries = live(sample(250));
    let mut store = MemStore::new();
    let cfg = BuildConfig {
        chunk_size: CS,
        max_entries: 100,
    };
    let segs = build_segments(cfg, 1, entries.clone(), &mut store).unwrap();
    assert!(segs.len() >= 2);
    let mut got = Vec::new();
    for desc in &segs {
        got.extend(
            walk(SegmentEntries::open(
                desc,
                CS,
                FnChunks(chunks(&store, desc)),
            ))
            .unwrap(),
        );
    }
    assert_eq!(got, entries);
}

#[test]
fn tampered_chunk_fails_the_walk_before_any_entry() {
    let mut store = MemStore::new();
    let segs = build(&mut store, 1, live(sample(200)));
    let root = segs[0].chunks[0].root;
    let mut bytes = store.chunk(&root).unwrap().to_vec();
    bytes[100] ^= 0xff;
    store.insert(root, bytes);
    let err = walk(SegmentEntries::open(
        &segs[0],
        CS,
        FnChunks(chunks(&store, &segs[0])),
    ))
    .unwrap_err();
    assert!(
        matches!(err, Error::ChunkMismatch(id) if id == root),
        "{err}"
    );
}

#[test]
fn preverified_rejects_a_short_chunk() {
    let mut store = MemStore::new();
    let segs = build(&mut store, 1, live(sample(40)));
    let err = SegmentEntries::open_preverified(
        &segs[0],
        CS,
        FnChunks(|_i| Ok(Arc::<[u8]>::from(&b"short"[..]))),
    )
    .next_entry()
    .unwrap_err();
    assert!(matches!(err, Error::ChunkMismatch(_)), "{err}");
}
