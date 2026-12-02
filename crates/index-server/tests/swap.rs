//! Manifest hot swap and reload policy (state level plus HTTP checks).

mod common;

use std::sync::Arc;

use common::*;
use index_format::{BuildConfig, MemStore};
use index_server::testing::{synthetic_records, write_segments};
use index_server::{store, AppState, ReloadOutcome};

fn open(f: &index_server::testing::Fixture) -> AppState {
    AppState::open(&f.dir, f.public_key(), 16).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn append_reuses_unchanged_packs_over_http() {
    let d = tempfile::tempdir().unwrap();
    let mut f = base_fixture(d.path());
    let s = serve(&f).await;
    let before = s.state().current();
    let p1 = before.pack(1).unwrap();
    // Verify one chunk so we can see its state carried over.
    before.chunk_at(1, 0).unwrap().verified_bytes().unwrap();
    f.append_delta(live(vec![record("zzz-new", 5, "Brand New")]))
        .unwrap();
    assert_eq!(
        s.state().reload().await,
        ReloadOutcome::Adopted { sequence: 2 }
    );
    let after = s.state().current();
    assert!(
        Arc::ptr_eq(&p1, &after.pack(1).unwrap()),
        "unchanged segment must reuse its mapping"
    );
    assert!(
        after.chunk_at(1, 0).unwrap().is_verified(),
        "verification state carried over"
    );
    let r = reqwest::get(url(&s, "/v1/items/zzz-new")).await.unwrap();
    assert_eq!(r.status(), 200);
    let r = reqwest::get(url(&s, "/manifest")).await.unwrap();
    assert_eq!(r.headers()["x-manifest-sequence"], "2");
    assert_eq!(s.state().reload().await, ReloadOutcome::Unchanged);
    s.shutdown().await.unwrap();
}

#[test]
fn stale_manifest_refused() {
    let d = tempfile::tempdir().unwrap();
    let mut f = base_fixture(d.path());
    let old = f.signed.clone();
    let st = open(&f);
    f.append_delta(live(vec![record("zzz", 1, "x")])).unwrap();
    assert_eq!(st.reload_blocking(), ReloadOutcome::Adopted { sequence: 2 });
    // Bypass the publisher (which also refuses) to put an older manifest on disk.
    std::fs::write(store::manifest_path(d.path()), old.as_bytes()).unwrap();
    assert!(matches!(st.reload_blocking(), ReloadOutcome::Refused(r) if r.contains("not newer")));
    assert_eq!(st.current().sequence(), 2);
}

#[test]
fn skipped_generation_adopted() {
    let d = tempfile::tempdir().unwrap();
    let mut f = base_fixture(d.path());
    let st = open(&f);
    // n+1 is built and installed but the server never reloads; then n+2.
    f.append_delta(live(vec![record("zz1", 1, "x")])).unwrap();
    f.append_delta(live(vec![record("zz2", 2, "y")])).unwrap();
    assert_eq!(st.reload_blocking(), ReloadOutcome::Adopted { sequence: 3 });
    assert!(st.current().index().get("zz1").unwrap().is_some());
}

#[test]
fn changed_chunk_size_refused() {
    let d = tempfile::tempdir().unwrap();
    let f = base_fixture(d.path());
    let st = open(&f);
    let cs2 = CS * 2;
    let segs = write_segments(
        d.path(),
        BuildConfig {
            chunk_size: cs2,
            max_entries: 1 << 20,
        },
        f.next_seq(),
        live(synthetic_records(50)),
    )
    .unwrap();
    let mut m = f.manifest.successor(f.signed.id(), segs, 5);
    m.chunk_size = cs2;
    let s = m.sign(&f.key).unwrap();
    store::install_manifest(d.path(), &s, &f.public_key()).unwrap();
    assert!(matches!(st.reload_blocking(), ReloadOutcome::Refused(r) if r.contains("chunk size")));
    assert_eq!(st.current().sequence(), 1);
}

#[test]
fn conflicting_descriptor_refused() {
    let d = tempfile::tempdir().unwrap();
    let f = base_fixture(d.path());
    let st = open(&f);
    let mut mem = MemStore::new();
    let mut other = build_mem(f.cfg, 99, live(vec![record("aaa", 1, "x")]), &mut mem);
    other.seq = 1; // claims seq 1 with different chunks
    let mut segs = f.manifest.segments.clone();
    segs[0] = other;
    let (s, _) = f.successor(segs).unwrap();
    // Write directly: the publisher would refuse (pack length) before the server sees it.
    std::fs::write(store::manifest_path(d.path()), s.as_bytes()).unwrap();
    assert!(
        matches!(st.reload_blocking(), ReloadOutcome::Refused(r) if r.contains("different descriptor"))
    );
    assert_eq!(st.current().sequence(), 1);
}

#[test]
fn missing_pack_refuses_reload() {
    let d = tempfile::tempdir().unwrap();
    let mut f = base_fixture(d.path());
    let st = open(&f);
    f.append_delta(live(vec![record("zzz", 1, "x")])).unwrap();
    std::fs::remove_file(store::pack_path(d.path(), 3)).unwrap();
    assert!(matches!(st.reload_blocking(), ReloadOutcome::Refused(r) if r.contains("segment 3")));
    assert_eq!(st.current().sequence(), 1);
}

#[test]
fn body_survives_swap_that_drops_its_segment() {
    let d = tempfile::tempdir().unwrap();
    let f = base_fixture(d.path());
    let st = open(&f);
    let h = st.current().chunk_at(1, 0).unwrap();
    let body = h.verified_bytes().unwrap();
    let copy = body.to_vec();
    drop(h);
    // Successor keeps only segment 2 (as after a rewrite) and the pack file of 1 is deleted.
    let (s, _) = f.successor(vec![f.manifest.segments[1].clone()]).unwrap();
    store::install_manifest(d.path(), &s, &f.public_key()).unwrap();
    assert_eq!(st.reload_blocking(), ReloadOutcome::Adopted { sequence: 2 });
    assert!(st.current().pack(1).is_none());
    std::fs::remove_file(store::pack_path(d.path(), 1)).unwrap();
    assert_eq!(&body[..], &copy[..]);
}

#[test]
fn repeated_roots_and_chunk_at() {
    let d = tempfile::tempdir().unwrap();
    let recs = live(synthetic_records(300));
    let mut f = index_server::testing::Fixture::create(
        d.path(),
        index_server::testing::test_key(4),
        CS,
        1 << 20,
        recs.clone(),
    )
    .unwrap();
    // A delta with identical entries has identical chunks (the stream does not carry the seq).
    f.append_delta(recs).unwrap();
    let a = &f.manifest.segments[0];
    let b = &f.manifest.segments[1];
    assert_eq!(a.chunks, b.chunks);
    let st = open(&f);
    let snap = st.current();
    assert_eq!(snap.chunk_count(), a.chunks.len());
    for i in 0..a.chunks.len() {
        let x = snap.chunk_at(a.seq, i).unwrap();
        let y = snap.chunk_at(b.seq, i).unwrap();
        assert_eq!((x.seq(), y.seq()), (a.seq, b.seq));
        assert_eq!(x.verified_bytes().unwrap(), y.verified_bytes().unwrap());
        assert_eq!(
            snap.chunk(&a.chunks[i].root).unwrap().root(),
            a.chunks[i].root
        );
    }
    assert!(snap.chunk_at(a.seq, a.chunks.len()).is_none());
    assert!(snap.chunk_at(999, 0).is_none());
}

#[test]
fn overlapping_reloads_are_monotonic() {
    let d = tempfile::tempdir().unwrap();
    let mut f = base_fixture(d.path());
    let st = open(&f);
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut hs = Vec::new();
    for _ in 0..6 {
        let st = st.clone();
        let stop = stop.clone();
        hs.push(std::thread::spawn(move || {
            let mut last = 0;
            let mut seen = Vec::new();
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                st.reload_blocking();
                let s = st.current().sequence();
                assert!(s >= last, "sequence went from {last} to {s}");
                last = s;
                seen.push(s);
            }
            seen
        }));
    }
    f.append_delta(live(vec![record("zz1", 1, "x")])).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(30));
    f.append_delta(live(vec![record("zz2", 2, "y")])).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(30));
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    for h in hs {
        h.join().unwrap();
    }
    // At least one reload after n+2 is installed.
    let o = st.reload_blocking();
    assert!(
        o == ReloadOutcome::Unchanged || o == ReloadOutcome::Adopted { sequence: 3 },
        "{o:?}"
    );
    assert_eq!(st.current().sequence(), 3);
}
