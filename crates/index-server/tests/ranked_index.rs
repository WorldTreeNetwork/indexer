//! Ranked title index lifecycle: the ADDED "Ranked title index" scenarios of
//! openspec/changes/add-ranked-title-search/ (pairing, append catch-up,
//! rebuild, supersession, crash images, ownership and retirement).
//!
//! A crash is simulated by copying the data directory (packs, manifest and
//! search directory) while the indexer is paused at the crash point, then
//! starting a fresh server on the copy.

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use common::*;
use index_format::{Entry, Record};
use index_server::ranked::entries::{Merged, SegEntries};
use index_server::ranked::store::{read_payload, Generation};
use index_server::ranked::{SearchConfig, Stage, StatsView};
use index_server::search::SearchJson;
use index_server::testing::{synthetic_records, test_key, write_segments, Fixture};
use index_server::{store, AppState, ReloadOutcome, RunningServer};

fn rec(id: &str, h: u8, title: &str) -> Record {
    Record {
        identifier: id.into(),
        infohash: [h; 20],
        title: title.into(),
        size: 7,
        mediatype: "texts".into(),
        collections: vec![],
    }
}

/// 60 records `r000..r059` titled "base word N" in two segments.
fn base_records() -> Vec<Record> {
    (0..60u8)
        .map(|i| rec(&format!("r{i:03}"), i, &format!("base word {i}")))
        .collect()
}

fn fixture(dir: &Path) -> Fixture {
    Fixture::create(dir, test_key(5), CS, 40, live(base_records())).unwrap()
}

/// Install a non-append successor: one new segment holding `entries`,
/// dropping every older segment.
fn rewrite(f: &mut Fixture, entries: Vec<Entry>) {
    let segs = write_segments(&f.dir, f.cfg, f.next_seq(), entries).unwrap();
    let (s, m) = f.successor(segs).unwrap();
    store::install_manifest(&f.dir, &s, &f.public_key()).unwrap();
    f.adopt(s, m);
}

fn cfg_with(hook: Option<index_server::ranked::TestHook>) -> SearchConfig {
    SearchConfig {
        test_hook: hook,
        ..search_cfg()
    }
}

async fn serve_hook(
    dir: &Path,
    f: &Fixture,
    hook: Option<index_server::ranked::TestHook>,
) -> RunningServer {
    serve_search(dir, f.public_key(), cfg_with(hook)).await
}

async fn search(s: &RunningServer, q: &str) -> (u64, SearchJson) {
    let r = reqwest::get(url(s, &format!("/v1/search?{q}")))
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let seq = r.headers()["x-manifest-sequence"]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    (seq, r.json().await.unwrap())
}

fn ids(j: &SearchJson) -> Vec<String> {
    let mut v: Vec<String> = j.records.iter().map(|r| r.identifier.clone()).collect();
    v.sort();
    v
}

fn gen(dir: &Path, n: u64) -> PathBuf {
    dir.join("search").join(format!("g-{n}"))
}

fn stats(s: &RunningServer) -> StatsView {
    s.state().ranked().stats()
}

fn reader_dir(s: &RunningServer) -> PathBuf {
    s.state()
        .edition()
        .ranked
        .as_ref()
        .unwrap()
        .generation_dir()
        .to_path_buf()
}

/// Payload sequence of the last commit in a generation directory.
fn committed_sequence(dir: &Path) -> Option<u64> {
    let g = Generation::open(0, dir.to_path_buf(), 1).ok()?;
    read_payload(g.index()).map(|p| p.sequence)
}

// ---------------------------------------------------------------- entry walk

#[test]
fn segment_walk_matches_point_lookups() {
    let d = tempfile::tempdir().unwrap();
    // Titles of varied length force chunk-end padding of every size.
    let mut rs: Vec<Record> = synthetic_records(1200);
    for (i, r) in rs.iter_mut().enumerate() {
        r.title.push_str(&"x".repeat((i * 37) % 3000));
    }
    let mut f = Fixture::create(d.path(), test_key(3), CS, 500, live(rs)).unwrap();
    f.append_delta(vec![
        Entry::Tombstone("item-000003".into()),
        Entry::Live(rec("item-000010", 9, "replaced")),
        Entry::Live(rec("zzz-new", 9, "added")),
    ])
    .unwrap();
    let st = AppState::open(&f.dir, f.public_key(), 64).unwrap();
    let snap = st.current();
    let mut total = 0;
    for desc in &snap.manifest().segments {
        let mut it = SegEntries::new(&snap, desc);
        let mut n = 0;
        while it.next_entry().unwrap().is_some() {
            n += 1;
        }
        assert_eq!(n, desc.record_count);
        total += n;
    }
    assert_eq!(total, 1203);
    let mut m = Merged::new(&snap).unwrap();
    let mut visible = 0;
    while let Some((r, seq)) = m.next_record().unwrap() {
        visible += 1;
        assert_eq!(snap.index().get(&r.identifier).unwrap().as_ref(), Some(&r));
        if r.identifier.starts_with("zzz") || r.identifier == "item-000010" {
            assert_eq!(seq, snap.manifest().max_seq().unwrap(), "newest wins");
        }
    }
    // 1200 base - 1 tombstoned + 1 added.
    assert_eq!(visible, 1200);
    assert!(snap.index().get("item-000003").unwrap().is_none());
}

// ---------------------------------------------------------------- restart and shutdown

#[tokio::test(flavor = "multi_thread")]
async fn startup_reuses_a_paired_index_and_shutdown_keeps_it() {
    let d = tempfile::tempdir().unwrap();
    let f = fixture(d.path());
    let s = serve_hook(&f.dir, &f, None).await;
    wait_ranked(&s, 1).await;
    assert_eq!(stats(&s).rebuilds, 1);
    assert_eq!(reader_dir(&s), gen(&f.dir, 1));
    let before = search(&s, "q=base+word").await.1;
    s.shutdown().await.unwrap();
    // Graceful shutdown keeps the answering generation and its commit.
    assert!(gen(&f.dir, 1).exists());
    assert_eq!(committed_sequence(&gen(&f.dir, 1)), Some(1));

    let s = serve_hook(&f.dir, &f, None).await;
    wait_ranked(&s, 1).await;
    let st = stats(&s);
    assert_eq!((st.opens, st.rebuilds, st.catchups), (1, 0, 0), "{st:?}");
    assert_eq!(reader_dir(&s), gen(&f.dir, 1));
    let after = search(&s, "q=base+word").await.1;
    assert_eq!(after, before);
    assert!(after.ranked);
    s.shutdown().await.unwrap();
}

// ---------------------------------------------------------------- append catch-up

#[tokio::test(flavor = "multi_thread")]
async fn append_catch_up_hides_replaced_records() {
    let d = tempfile::tempdir().unwrap();
    let mut f = fixture(d.path());
    let s = serve_hook(&f.dir, &f, None).await;
    wait_ranked(&s, 1).await;
    assert_eq!(ids(&search(&s, "q=word+7").await.1), ["r007"]);
    f.append_delta(vec![
        Entry::Live(rec("r007", 7, "fresh title seven")),
        Entry::Tombstone("r008".into()),
    ])
    .unwrap();
    assert_eq!(
        s.state().reload().await,
        ReloadOutcome::Adopted { sequence: 2 }
    );
    wait_ranked(&s, 2).await;
    let (seq, j) = search(&s, "q=word+7").await;
    assert_eq!(seq, 2);
    assert_eq!(j.search_sequence, Some(2));
    assert!(j.records.is_empty(), "old title must not match");
    assert_eq!(j.total, 0);
    assert_eq!(ids(&search(&s, "q=fresh+seven").await.1), ["r007"]);
    let j = search(&s, "q=word+8").await.1;
    assert_eq!(j.total, 0, "tombstoned record is not found");
    assert_eq!(search(&s, "q=base+word").await.1.total, 58);
    let st = stats(&s);
    assert_eq!((st.rebuilds, st.catchups), (1, 1), "{st:?}");
    assert_eq!(reader_dir(&s), gen(&f.dir, 1));
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn successive_in_place_readers_keep_the_directory() {
    let d = tempfile::tempdir().unwrap();
    let mut f = fixture(d.path());
    let s = serve_hook(&f.dir, &f, None).await;
    wait_ranked(&s, 1).await;
    let first = s.state().edition();
    for (i, seq) in [(1u8, 2u64), (2, 3)] {
        f.append_delta(live(vec![rec(
            &format!("zz{i}"),
            100 + i,
            &format!("added {i}"),
        )]))
        .unwrap();
        s.state().reload().await;
        wait_ranked(&s, seq).await;
        assert_eq!(reader_dir(&s), gen(&f.dir, 1));
        assert!(gen(&f.dir, 1).exists());
    }
    // The first reader (same generation) is dropped: nothing is deleted.
    drop(first);
    assert!(gen(&f.dir, 1).exists());
    assert_eq!(search(&s, "q=added").await.1.total, 2);
    assert_eq!(committed_sequence(&gen(&f.dir, 1)), Some(3));
    let st = stats(&s);
    assert_eq!((st.rebuilds, st.catchups), (1, 2), "{st:?}");
    s.shutdown().await.unwrap();
    assert!(gen(&f.dir, 1).exists());
}

// ---------------------------------------------------------------- supersession

#[tokio::test(flavor = "multi_thread")]
async fn superseded_catch_up_rolls_back_then_rebuilds() {
    let d = tempfile::tempdir().unwrap();
    let mut f = fixture(d.path());
    let g1 = gen(&f.dir, 1);
    let seen_at_rebuild: Arc<Mutex<Option<Option<u64>>>> = Arc::default();
    let seen = seen_at_rebuild.clone();
    let g1c = g1.clone();
    let (hook, pause) = pause_at(
        |s| matches!(s, Stage::CatchUpApplied { .. }),
        move |s| {
            if *s == (Stage::RebuildStarted { n: 2 }) {
                // What g-1 has committed when the next update starts.
                *seen.lock().unwrap() = Some(committed_sequence(&g1c));
            }
        },
    );
    let s = serve_hook(&f.dir, &f, Some(hook)).await;
    wait_ranked(&s, 1).await;
    f.append_delta(live(vec![rec("zz-marker", 99, "uncommitted marker")]))
        .unwrap();
    s.state().reload().await;
    pause.reached().await;
    // Applied but not committed: g-1 still commits sequence 1.
    assert_eq!(committed_sequence(&g1), Some(1));
    // A manifest that drops segments supersedes the update.
    rewrite(&mut f, live(base_records()[..30].to_vec()));
    assert_eq!(
        s.state().reload().await,
        ReloadOutcome::Adopted { sequence: 3 }
    );
    pause.release();
    wait_ranked(&s, 3).await;
    let st = stats(&s);
    assert_eq!(
        (st.rollbacks, st.catchups, st.rebuilds),
        (1, 0, 2),
        "{st:?}"
    );
    assert_eq!(*seen_at_rebuild.lock().unwrap(), Some(Some(1)));
    assert_eq!(reader_dir(&s), gen(&f.dir, 2));
    let (_, j) = search(&s, "q=marker").await;
    assert_eq!((j.total, j.search_sequence), (0, Some(3)));
    assert_eq!(search(&s, "q=base+word").await.1.total, 30);
    eventually(30, "g-1 retired and deleted", || !g1.exists()).await;
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn append_catch_up_retargets_to_a_newer_append() {
    let d = tempfile::tempdir().unwrap();
    let mut f = fixture(d.path());
    let (hook, pause) = pause_at(|s| matches!(s, Stage::CatchUpApplied { .. }), |_| {});
    let s = serve_hook(&f.dir, &f, Some(hook)).await;
    wait_ranked(&s, 1).await;
    f.append_delta(live(vec![rec("zz1", 1, "first append")]))
        .unwrap();
    s.state().reload().await;
    pause.reached().await;
    f.append_delta(live(vec![rec("zz2", 2, "second append")]))
        .unwrap();
    s.state().reload().await;
    pause.release();
    wait_ranked(&s, 3).await;
    let st = stats(&s);
    assert_eq!(
        (st.rollbacks, st.catchups, st.rebuilds),
        (0, 1, 1),
        "{st:?}"
    );
    assert_eq!(search(&s, "q=append").await.1.total, 2);
    s.shutdown().await.unwrap();
}

// ---------------------------------------------------------------- non-append rebuild

#[tokio::test(flavor = "multi_thread")]
async fn rebuild_after_a_non_append_manifest() {
    let d = tempfile::tempdir().unwrap();
    let mut f = fixture(d.path());
    let (hook, pause) = pause_at(|s| *s == (Stage::RebuildAdded { n: 2 }), |_| {});
    let s = serve_hook(&f.dir, &f, Some(hook)).await;
    wait_ranked(&s, 1).await;
    // Compaction: r000..r029 survive, r005 retitled, r040 dropped.
    let mut kept = base_records()[..30].to_vec();
    kept[5].title = "compacted five".into();
    rewrite(&mut f, live(kept));
    assert_eq!(
        s.state().reload().await,
        ReloadOutcome::Adopted { sequence: 2 }
    );
    pause.reached().await;
    // The old generation keeps answering, hydrated from sequence 2.
    let (seq, j) = search(&s, "q=word+40").await;
    assert_eq!((seq, j.search_sequence, j.ranked), (2, Some(1), true));
    assert_eq!(j.total, 1);
    assert!(j.records.is_empty(), "r040 is no longer held");
    let (_, j) = search(&s, "q=word+5").await;
    assert_eq!(ids(&j), ["r005"]);
    assert_eq!(j.records[0].title, "compacted five");
    assert!(gen(&f.dir, 1).exists());
    pause.release();
    wait_ranked(&s, 2).await;
    assert_eq!(reader_dir(&s), gen(&f.dir, 2));
    let (_, j) = search(&s, "q=word+40").await;
    assert_eq!((j.total, j.search_sequence), (0, Some(2)));
    assert_eq!(ids(&search(&s, "q=compacted").await.1), ["r005"]);
    // The old generation is removed once its last reader is gone.
    eventually(30, "g-1 deleted", || !gen(&f.dir, 1).exists()).await;
    s.shutdown().await.unwrap();
    assert!(gen(&f.dir, 2).exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn old_index_outlives_its_last_request() {
    let d = tempfile::tempdir().unwrap();
    let mut f = fixture(d.path());
    let (hook, pause) = pause_at(|s| *s == Stage::Hydrating, |_| {});
    let s = serve_hook(&f.dir, &f, Some(hook)).await;
    wait_ranked(&s, 1).await;
    let u = url(&s, "/v1/search?q=word+12");
    let req = tokio::spawn(async move {
        reqwest::get(u)
            .await
            .unwrap()
            .json::<SearchJson>()
            .await
            .unwrap()
    });
    pause.reached().await;
    rewrite(&mut f, live(base_records()[10..20].to_vec()));
    s.state().reload().await;
    wait_ranked(&s, 2).await;
    assert_eq!(reader_dir(&s), gen(&f.dir, 2));
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(
        gen(&f.dir, 1).exists(),
        "a request still holds the old reader"
    );
    pause.release();
    let j = req.await.unwrap();
    assert_eq!((j.search_sequence, j.ranked), (Some(1), true));
    assert_eq!(ids(&j), ["r012"]);
    eventually(30, "g-1 deleted after its last request", || {
        !gen(&f.dir, 1).exists()
    })
    .await;
    s.shutdown().await.unwrap();
}

// ---------------------------------------------------------------- crash images

#[tokio::test(flavor = "multi_thread")]
async fn restart_during_a_non_append_rebuild() {
    let d = tempfile::tempdir().unwrap();
    let mut f = fixture(d.path());
    let (hook, pause) = pause_at(|s| *s == (Stage::RebuildAdded { n: 2 }), |_| {});
    let s = serve_hook(&f.dir, &f, Some(hook)).await;
    wait_ranked(&s, 1).await;
    rewrite(&mut f, live(base_records()[..30].to_vec()));
    s.state().reload().await;
    pause.reached().await;
    let image = tempfile::tempdir().unwrap();
    copy_dir(&f.dir, image.path());
    pause.release();
    s.shutdown().await.unwrap();

    assert!(gen(image.path(), 1).exists() && gen(image.path(), 2).exists());
    let (hook, pause) = pause_at(|s| matches!(s, Stage::RebuildStarted { .. }), |_| {});
    let s = serve_hook(image.path(), &f, Some(hook)).await;
    pause.reached().await;
    // The old generation is not an append ancestor: deleted, never opened.
    assert!(!gen(image.path(), 1).exists());
    assert!(!gen(image.path(), 2).exists(), "incomplete rebuild deleted");
    let (seq, j) = search(&s, "q=base+word").await;
    assert_eq!((seq, j.ranked, j.search_sequence), (2, false, None));
    pause.release();
    wait_ranked(&s, 2).await;
    let st = stats(&s);
    assert_eq!((st.opens, st.rebuilds), (0, 1), "{st:?}");
    assert_eq!(search(&s, "q=base+word").await.1.total, 30);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn crash_mid_rebuild_uses_the_complete_index() {
    let d = tempfile::tempdir().unwrap();
    let mut f = fixture(d.path());
    let first = f.signed.clone();
    let (hook, pause) = pause_at(|s| *s == (Stage::RebuildAdded { n: 2 }), |_| {});
    let s = serve_hook(&f.dir, &f, Some(hook)).await;
    wait_ranked(&s, 1).await;
    rewrite(&mut f, live(base_records()[..30].to_vec()));
    s.state().reload().await;
    pause.reached().await;
    let image = tempfile::tempdir().unwrap();
    copy_dir(&f.dir, image.path());
    pause.release();
    s.shutdown().await.unwrap();

    // The crash image still has the manifest of sequence 1 installed.
    std::fs::write(store::manifest_path(image.path()), first.as_bytes()).unwrap();
    assert_eq!(
        committed_sequence(&gen(image.path(), 2)),
        None,
        "no commit yet"
    );
    let s = serve_hook(image.path(), &f, None).await;
    wait_ranked(&s, 1).await;
    assert!(!gen(image.path(), 2).exists(), "incomplete index deleted");
    assert_eq!(reader_dir(&s), gen(image.path(), 1));
    let st = stats(&s);
    assert_eq!((st.opens, st.rebuilds), (1, 0), "{st:?}");
    assert_eq!(search(&s, "q=base+word").await.1.total, 60);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn crash_before_catch_up_commit() {
    let d = tempfile::tempdir().unwrap();
    let mut f = fixture(d.path());
    let (hook, pause) = pause_at(|s| matches!(s, Stage::CatchUpApplied { .. }), |_| {});
    let s = serve_hook(&f.dir, &f, Some(hook)).await;
    wait_ranked(&s, 1).await;
    f.append_delta(vec![
        Entry::Live(rec("r001", 1, "after crash")),
        Entry::Tombstone("r002".into()),
    ])
    .unwrap();
    s.state().reload().await;
    pause.reached().await;
    let image = tempfile::tempdir().unwrap();
    copy_dir(&f.dir, image.path());
    pause.release();
    s.shutdown().await.unwrap();

    // The image's commit is still sequence 1: no uncommitted state is readable.
    assert_eq!(committed_sequence(&gen(image.path(), 1)), Some(1));
    let s = serve_hook(image.path(), &f, None).await;
    wait_ranked(&s, 2).await;
    let st = stats(&s);
    assert_eq!((st.rebuilds, st.catchups), (0, 1), "{st:?}");
    assert_eq!(reader_dir(&s), gen(image.path(), 1));
    assert_eq!(ids(&search(&s, "q=after+crash").await.1), ["r001"]);
    assert_eq!(search(&s, "q=word+2").await.1.total, 0);
    assert_eq!(search(&s, "q=word+1").await.1.total, 0);
    s.shutdown().await.unwrap();
}

// ---------------------------------------------------------------- foreign or corrupt

#[tokio::test(flavor = "multi_thread")]
async fn foreign_index_is_rebuilt() {
    let a = tempfile::tempdir().unwrap();
    let fa = fixture(a.path());
    let s = serve_hook(&fa.dir, &fa, None).await;
    wait_ranked(&s, 1).await;
    s.shutdown().await.unwrap();

    // Another publisher's data directory, with A's search directory.
    let b = tempfile::tempdir().unwrap();
    let fb = Fixture::create(
        b.path(),
        test_key(6),
        CS,
        40,
        live(base_records()[..20].to_vec()),
    )
    .unwrap();
    copy_dir(&fa.dir.join("search"), &fb.dir.join("search"));
    let (hook, pause) = pause_at(|s| matches!(s, Stage::RebuildStarted { .. }), |_| {});
    let s = serve_hook(&fb.dir, &fb, Some(hook)).await;
    pause.reached().await;
    assert!(!gen(&fb.dir, 1).exists(), "foreign generation deleted");
    let j = search(&s, "q=base+word").await.1;
    assert!(!j.ranked, "scan until a fresh index is built");
    assert_eq!(j.total, 20);
    pause.release();
    wait_ranked(&s, 1).await;
    let j = search(&s, "q=base+word").await.1;
    assert!(j.ranked);
    assert_eq!(j.total, 20);
    assert_eq!(reader_dir(&s), gen(&fb.dir, 2));
    assert_eq!(stats(&s).rebuilds, 1);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn corrupt_index_is_rebuilt() {
    for case in ["truncate-largest", "garbage-meta", "no-payload"] {
        let d = tempfile::tempdir().unwrap();
        let f = fixture(d.path());
        let s = serve_hook(&f.dir, &f, None).await;
        wait_ranked(&s, 1).await;
        s.shutdown().await.unwrap();
        let g1 = gen(&f.dir, 1);
        match case {
            "truncate-largest" => {
                let big = std::fs::read_dir(&g1)
                    .unwrap()
                    .map(|e| e.unwrap().path())
                    .filter(|p| p.file_name().unwrap() != "meta.json")
                    .max_by_key(|p| std::fs::metadata(p).unwrap().len())
                    .unwrap();
                let len = std::fs::metadata(&big).unwrap().len();
                std::fs::OpenOptions::new()
                    .write(true)
                    .open(&big)
                    .unwrap()
                    .set_len(len / 2)
                    .unwrap();
            }
            "garbage-meta" => std::fs::write(g1.join("meta.json"), b"{\"trunc").unwrap(),
            _ => {
                // A generation directory with an index but no payload commit.
                std::fs::remove_dir_all(&g1).unwrap();
                std::fs::create_dir_all(&g1).unwrap();
                tantivy_empty_index(&g1);
            }
        }
        let (hook, pause) = pause_at(|s| matches!(s, Stage::RebuildStarted { .. }), |_| {});
        let s = serve_hook(&f.dir, &f, Some(hook)).await;
        pause.reached().await;
        assert!(!g1.exists(), "{case}: corrupt generation deleted");
        assert!(!search(&s, "q=base+word").await.1.ranked, "{case}");
        pause.release();
        wait_ranked(&s, 1).await;
        let j = search(&s, "q=base+word").await.1;
        assert!(j.ranked, "{case}");
        assert_eq!(j.total, 60, "{case}");
        let st = stats(&s);
        assert_eq!((st.opens, st.rebuilds), (0, 1), "{case}: {st:?}");
        s.shutdown().await.unwrap();
    }
}

fn tantivy_empty_index(dir: &Path) {
    let g = Generation::create(0, dir.to_path_buf(), 1).unwrap();
    assert!(read_payload(g.index()).is_none());
}

// ---------------------------------------------------------------- adoption

#[tokio::test(flavor = "multi_thread")]
async fn adoption_does_not_wait() {
    let d = tempfile::tempdir().unwrap();
    let mut f = fixture(d.path());
    let (hook, pause) = pause_at(|s| matches!(s, Stage::RebuildAdded { .. }), |_| {});
    let s = serve_hook(&f.dir, &f, Some(hook)).await;
    pause.reached().await;
    f.append_delta(live(vec![rec("zz", 1, "newer")])).unwrap();
    let out = tokio::time::timeout(std::time::Duration::from_secs(10), s.state().reload())
        .await
        .expect("reload must not wait on the rebuild");
    assert_eq!(out, ReloadOutcome::Adopted { sequence: 2 });
    let r = reqwest::get(url(&s, "/manifest")).await.unwrap();
    assert_eq!(r.headers()["x-manifest-sequence"], "2");
    let r = reqwest::get(url(&s, "/v1/items/zz")).await.unwrap();
    assert_eq!(r.status(), 200);
    assert!(s.state().edition().ranked.is_none());
    pause.release();
    wait_ranked(&s, 2).await;
    assert_eq!(ids(&search(&s, "q=newer").await.1), ["zz"]);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn custom_search_dir() {
    let d = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let f = fixture(d.path());
    let s = serve_search(
        &f.dir,
        f.public_key(),
        SearchConfig {
            dir: Some(elsewhere.path().join("idx")),
            ..search_cfg()
        },
    )
    .await;
    wait_ranked(&s, 1).await;
    assert!(elsewhere.path().join("idx").join("g-1").exists());
    assert!(!f.dir.join("search").exists());
    s.shutdown().await.unwrap();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn directory_sync_failure_fails_the_job_before_publishing() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let mut f = fixture(d.path());
    let g1 = gen(&f.dir, 1);
    let g1c = g1.clone();
    let blocked = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let b2 = blocked.clone();
    let hook = index_server::ranked::TestHook(Arc::new(move |s: Stage| {
        if s == (Stage::Committed { n: 1 }) {
            // Make the directory unopenable for the sync that follows.
            std::fs::set_permissions(&g1c, std::fs::Permissions::from_mode(0o300)).unwrap();
            b2.store(
                std::fs::File::open(&g1c).is_err(),
                std::sync::atomic::Ordering::SeqCst,
            );
        }
    }));
    let s = serve_hook(&f.dir, &f, Some(hook)).await;
    let st = s.state().clone();
    eventually(60, "the job to fail", || {
        st.ranked().stats().failures == 1 || st.edition().ranked.is_some()
    })
    .await;
    std::fs::set_permissions(&g1, std::fs::Permissions::from_mode(0o755)).ok();
    if !blocked.load(std::sync::atomic::Ordering::SeqCst) {
        // Running with privileges that ignore directory permissions.
        s.shutdown().await.unwrap();
        return;
    }
    assert_eq!(stats(&s).failures, 1);
    assert!(s.state().edition().ranked.is_none(), "nothing published");
    assert!(!search(&s, "q=base+word").await.1.ranked);
    // Retried at the next adoption, into a new generation.
    f.append_delta(live(vec![rec("zz", 1, "later")])).unwrap();
    s.state().reload().await;
    wait_ranked(&s, 2).await;
    assert_eq!(reader_dir(&s), gen(&f.dir, 2));
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn reader_is_published_only_after_warm_up() {
    let d = tempfile::tempdir().unwrap();
    let f = fixture(d.path());
    let stages: Arc<Mutex<Vec<Stage>>> = Arc::default();
    let log = stages.clone();
    let (hook, pause) = pause_at(
        |s| matches!(s, Stage::BeforePublish { .. }),
        move |s| log.lock().unwrap().push(*s),
    );
    let s = serve_hook(&f.dir, &f, Some(hook)).await;
    assert_eq!(pause.reached().await, Stage::BeforePublish { sequence: 1 });
    // Committed, synced and warmed, but not yet visible to requests.
    assert!(s.state().edition().ranked.is_none());
    assert!(!search(&s, "q=base").await.1.ranked);
    assert_eq!(
        *stages.lock().unwrap(),
        [
            Stage::Startup,
            Stage::RebuildStarted { n: 1 },
            Stage::RebuildAdded { n: 1 },
            Stage::Committed { n: 1 },
            Stage::BeforePublish { sequence: 1 },
        ]
    );
    pause.release();
    wait_ranked(&s, 1).await;
    assert!(search(&s, "q=base").await.1.ranked);
    s.shutdown().await.unwrap();
}

// ---------------------------------------------------------------- rebuild starvation (decision 12)

/// More records than the indexer's 1024-entry check interval, so a newer
/// snapshot is seen inside the add loop and not only before the commit.
const LOOP_RECORDS: usize = 1500;

/// 1500 synthetic records in two base segments (seqs 1 and 2).
fn loop_fixture(dir: &Path) -> Fixture {
    Fixture::create(
        dir,
        test_key(5),
        CS,
        1000,
        live(synthetic_records(LOOP_RECORDS)),
    )
    .unwrap()
}

/// `n` records `w-<tag>-NNNN` titled "<tag> word N": a whole new lineage
/// state that drops every segment before it.
fn rewritten(tag: &str, n: usize) -> Vec<Entry> {
    live(
        (0..n)
            .map(|i| rec(&format!("w-{tag}-{i:04}"), 3, &format!("{tag} word {i}")))
            .collect(),
    )
}

/// Records every stage the indexer passes, for order assertions.
fn recorder() -> (index_server::ranked::TestHook, Arc<Mutex<Vec<Stage>>>) {
    let log: Arc<Mutex<Vec<Stage>>> = Arc::default();
    let l = log.clone();
    (
        index_server::ranked::TestHook(Arc::new(move |s: Stage| l.lock().unwrap().push(s))),
        log,
    )
}

fn published(log: &Mutex<Vec<Stage>>) -> Vec<u64> {
    log.lock()
        .unwrap()
        .iter()
        .filter_map(|s| match s {
            Stage::BeforePublish { sequence } => Some(*sequence),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn rebuild_survives_appends() {
    // At RebuildStarted the appends are seen by the add-loop check (and
    // again before commit); at RebuildAdded only by the pre-commit check.
    for at in [Stage::RebuildStarted { n: 1 }, Stage::RebuildAdded { n: 1 }] {
        let d = tempfile::tempdir().unwrap();
        let mut f = loop_fixture(d.path());
        let (rec_hook, log) = recorder();
        let (hook, pause) = pause_at(move |s| *s == at, |_| {});
        let s = serve_hook(&f.dir, &f, Some(compose(vec![rec_hook, hook]))).await;
        pause.reached().await;
        for (i, seq) in [(1u8, 2u64), (2, 3)] {
            f.append_delta(live(vec![rec(
                &format!("zz{i}"),
                i,
                &format!("appended {i}"),
            )]))
            .unwrap();
            assert_eq!(
                s.state().reload().await,
                ReloadOutcome::Adopted { sequence: seq }
            );
        }
        // A first rebuild: searches scan meanwhile.
        let (seq, j) = search(&s, "q=appended").await;
        assert_eq!((seq, j.ranked, j.total), (3, false, 2), "{at:?}");
        pause.release();
        wait_ranked(&s, 3).await;
        // Published for its own target, then caught up in place.
        assert_eq!(published(&log), [1, 3], "{at:?}");
        let st = stats(&s);
        assert_eq!(
            (st.rebuilds, st.catchups, st.abandoned),
            (1, 1, 0),
            "{at:?}: {st:?}"
        );
        let added = log
            .lock()
            .unwrap()
            .iter()
            .filter(|s| matches!(s, Stage::RebuildStarted { .. }))
            .count();
        assert_eq!(added, 1, "{at:?}: not restarted");
        assert_eq!(reader_dir(&s), gen(&f.dir, 1));
        let (_, j) = search(&s, "q=appended").await;
        assert_eq!((j.ranked, j.search_sequence, j.total), (true, Some(3), 2));
        assert_eq!(
            search(&s, "q=concert").await.1.search_sequence,
            Some(3),
            "{at:?}"
        );
        s.shutdown().await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn non_append_abandons_once_between_published_rebuilds() {
    let d = tempfile::tempdir().unwrap();
    let mut f = loop_fixture(d.path());
    let (rec_hook, log) = recorder();
    let (h1, p1) = pause_at(|s| *s == (Stage::RebuildStarted { n: 1 }), |_| {});
    let (h2, p2) = pause_at(|s| *s == (Stage::RebuildStarted { n: 2 }), |_| {});
    let (h3, p3) = pause_at(|s| *s == (Stage::RebuildStarted { n: 3 }), |_| {});
    let (h4, p4) = pause_at(|s| *s == (Stage::RebuildStarted { n: 4 }), |_| {});
    let s = serve_hook(&f.dir, &f, Some(compose(vec![rec_hook, h1, h2, h3, h4]))).await;

    // 1. First rebuild (g-1, sequence 1); a non-append is adopted: abandoned
    //    in the add loop, its files removed, a rebuild for sequence 2 starts.
    p1.reached().await;
    rewrite(&mut f, rewritten("two", LOOP_RECORDS));
    assert_eq!(
        s.state().reload().await,
        ReloadOutcome::Adopted { sequence: 2 }
    );
    p1.release();
    p2.reached().await;
    assert!(
        !log.lock().unwrap().contains(&Stage::RebuildAdded { n: 1 }),
        "abandoned inside the add loop"
    );
    eventually(30, "g-1 removed", || !gen(&f.dir, 1).exists()).await;
    assert_eq!(stats(&s).abandoned, 1);

    // 2. A second non-append during the replacement does not abandon it: it
    //    is published for its own sequence 2, then sequence 3 is rebuilt.
    rewrite(&mut f, rewritten("three", LOOP_RECORDS));
    assert_eq!(
        s.state().reload().await,
        ReloadOutcome::Adopted { sequence: 3 }
    );
    p2.release();
    p3.reached().await;
    assert_eq!(published(&log), [2]);
    let (seq, j) = search(&s, "q=two+word").await;
    assert_eq!(
        (seq, j.ranked, j.search_sequence, j.total),
        (3, true, Some(2), LOOP_RECORDS as u64)
    );
    assert!(j.records.is_empty(), "sequence 2's ids are no longer held");
    assert_eq!(reader_dir(&s), gen(&f.dir, 2));
    let st = stats(&s);
    assert_eq!((st.rebuilds, st.abandoned), (1, 1), "{st:?}");

    // 3. After that publish, a rebuild may be abandoned again (once).
    rewrite(&mut f, rewritten("four", LOOP_RECORDS));
    assert_eq!(
        s.state().reload().await,
        ReloadOutcome::Adopted { sequence: 4 }
    );
    p3.release();
    p4.reached().await;
    assert!(!log.lock().unwrap().contains(&Stage::RebuildAdded { n: 3 }));
    eventually(30, "g-3 removed", || !gen(&f.dir, 3).exists()).await;
    p4.release();
    wait_ranked(&s, 4).await;
    assert_eq!(published(&log), [2, 4]);
    let st = stats(&s);
    assert_eq!(
        (st.rebuilds, st.abandoned, st.catchups),
        (2, 2, 0),
        "{st:?}"
    );
    assert_eq!(reader_dir(&s), gen(&f.dir, 4));
    let (_, j) = search(&s, "q=four+word").await;
    assert_eq!((j.search_sequence, j.total), (Some(4), LOOP_RECORDS as u64));
    eventually(30, "g-2 retired", || !gen(&f.dir, 2).exists()).await;
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn second_non_append_before_commit_does_not_abandon() {
    // The bound holds at the pre-commit check too.
    let d = tempfile::tempdir().unwrap();
    let mut f = loop_fixture(d.path());
    let (rec_hook, log) = recorder();
    let (h1, p1) = pause_at(|s| *s == (Stage::RebuildAdded { n: 1 }), |_| {});
    let (h2, p2) = pause_at(|s| *s == (Stage::RebuildAdded { n: 2 }), |_| {});
    let s = serve_hook(&f.dir, &f, Some(compose(vec![rec_hook, h1, h2]))).await;
    p1.reached().await;
    rewrite(&mut f, rewritten("two", 50));
    s.state().reload().await;
    p1.release();
    p2.reached().await;
    assert_eq!(stats(&s).abandoned, 1, "abandoned before commit");
    rewrite(&mut f, rewritten("three", 50));
    s.state().reload().await;
    p2.release();
    wait_ranked(&s, 3).await;
    assert_eq!(published(&log), [2, 3]);
    let st = stats(&s);
    assert_eq!((st.rebuilds, st.abandoned), (2, 1), "{st:?}");
    assert_eq!(reader_dir(&s), gen(&f.dir, 3));
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn suffix_rollup_keeping_the_target_does_not_abandon() {
    let d = tempfile::tempdir().unwrap();
    let mut f = loop_fixture(d.path());
    let (rec_hook, log) = recorder();
    let (hook, pause) = pause_at(|s| *s == (Stage::RebuildStarted { n: 1 }), |_| {});
    let s = serve_hook(&f.dir, &f, Some(compose(vec![rec_hook, hook]))).await;
    pause.reached().await;
    // Two deltas (seqs 3, 4) after the target's segments 1 and 2 ...
    f.append_delta(live(vec![rec("zz1", 1, "delta one")]))
        .unwrap();
    s.state().reload().await;
    f.append_delta(live(vec![rec("zz2", 2, "delta two")]))
        .unwrap();
    s.state().reload().await;
    // ... rolled up into seq 5: not an append of sequence 3 (drops seqs 3
    // and 4), but an append of the target, which holds only 1 and 2.
    let prefix: Vec<_> = f.manifest.segments[..2].to_vec();
    let rolled = write_segments(
        &f.dir,
        f.cfg,
        f.next_seq(),
        live(vec![rec("zz1", 1, "delta one"), rec("zz2", 2, "delta two")]),
    )
    .unwrap();
    let mut segs = prefix;
    segs.extend(rolled);
    let (sm, m) = f.successor(segs).unwrap();
    store::install_manifest(&f.dir, &sm, &f.public_key()).unwrap();
    f.adopt(sm, m);
    assert_eq!(
        s.state().reload().await,
        ReloadOutcome::Adopted { sequence: 4 }
    );
    pause.release();
    wait_ranked(&s, 4).await;
    assert_eq!(published(&log), [1, 4]);
    let st = stats(&s);
    assert_eq!(
        (st.rebuilds, st.catchups, st.abandoned),
        (1, 1, 0),
        "{st:?}"
    );
    assert_eq!(reader_dir(&s), gen(&f.dir, 1));
    assert_eq!(search(&s, "q=delta").await.1.total, 2);
    s.shutdown().await.unwrap();
}
