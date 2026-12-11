//! Ranked `/v1/search` over real HTTP: the MODIFIED "Title search as JSON"
//! scenarios of openspec/specs/serve-http/spec.md.

mod common;

use std::time::Duration;

use common::*;
use index_format::{Entry, Record};
use index_server::ranked::{SearchConfig, Stage};
use index_server::search::SearchJson;
use index_server::testing::{test_key, Fixture};
use index_server::{start, Config, RunningServer};

fn rec(id: &str, h: u8, title: &str, mediatype: &str) -> Record {
    Record {
        identifier: id.into(),
        infohash: [h; 20],
        title: title.into(),
        size: 1000 + h as u64,
        mediatype: mediatype.into(),
        collections: vec!["c".into()],
    }
}

fn sorted(mut rs: Vec<Record>) -> Vec<Entry> {
    rs.sort_by(|a, b| a.identifier.cmp(&b.identifier));
    live(rs)
}

fn make(dir: &std::path::Path, rs: Vec<Record>, max_entries: u32) -> Fixture {
    Fixture::create(dir, test_key(11), CS, max_entries, sorted(rs)).unwrap()
}

async fn serve_full(
    f: &Fixture,
    search: SearchConfig,
    tweak: impl FnOnce(&mut Config),
) -> RunningServer {
    let mut cfg = Config {
        reload_interval: None,
        reload_on_sighup: false,
        ..Config::new(&f.dir, f.public_key())
    };
    cfg.search = search;
    tweak(&mut cfg);
    start(cfg).await.unwrap()
}

async fn get_raw(s: &RunningServer, q: &str) -> (u64, SearchJson) {
    let r = reqwest::get(url(s, &format!("/v1/search?{q}")))
        .await
        .unwrap();
    assert_eq!(r.status(), 200, "{q}");
    let seq = r.headers()["x-manifest-sequence"]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    (seq, r.json().await.unwrap())
}

async fn get(s: &RunningServer, q: &str) -> SearchJson {
    get_raw(s, q).await.1
}

fn ids(j: &SearchJson) -> Vec<&str> {
    j.records.iter().map(|r| r.identifier.as_str()).collect()
}

fn shadow_records() -> Vec<Record> {
    vec![
        // Identifier order would put the long title first.
        rec(
            "rec_a",
            1,
            "A long story with one shadow in it among many other words",
            "texts",
        ),
        rec("rec_b", 2, "Shadow", "audio"),
        rec("rec_c", 3, "The Shadow Strikes", "audio"),
        rec("rec_d", 4, "Nothing to see", "movies"),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn title_search_pages_by_relevance() {
    let d = tempfile::tempdir().unwrap();
    let f = make(d.path(), shadow_records(), 1000);
    let s = serve_full(&f, search_cfg(), |_| {}).await;
    wait_ranked(&s, 1).await;
    let j = get(&s, "q=shadow&limit=2").await;
    assert_eq!(ids(&j), ["rec_b", "rec_c"]);
    assert_eq!(j.total, 3);
    assert!(j.ranked);
    assert_eq!(j.search_sequence, Some(1));
    assert!(!j.total_is_lower_bound);
    assert_eq!(j.truncated, None);
    assert_eq!(j.exact, None);
    assert_eq!(j.counts.get("audio"), Some(&2));
    assert_eq!(j.counts.get("texts"), Some(&1));
    assert_eq!(j.counts.get("movies"), None);
    // The next page holds the least relevant match.
    let j = get(&s, "q=shadow&limit=2&offset=2").await;
    assert_eq!(ids(&j), ["rec_a"]);
    // Stemming: "shadows" finds "shadow"; every term must match.
    assert_eq!(get(&s, "q=shadows").await.total, 3);
    assert_eq!(ids(&get(&s, "q=shadow+strikes").await), ["rec_c"]);
    assert_eq!(get(&s, "q=shadow+zebra").await.total, 0);
    // No terms after analysis: no records, total 0.
    let j = get(&s, "q=%21%21%21").await;
    assert_eq!((j.total, j.records.len()), (0, 0));
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn ties_break_by_ascending_identifier() {
    let d = tempfile::tempdir().unwrap();
    let rs = (0..30)
        .rev()
        .map(|i| rec(&format!("tie_{i:02}"), i as u8, "same words here", "audio"))
        .collect();
    let f = make(d.path(), rs, 1000);
    let s = serve_full(&f, search_cfg(), |_| {}).await;
    wait_ranked(&s, 1).await;
    let j = get(&s, "q=same+words&limit=3&offset=1").await;
    assert_eq!(ids(&j), ["tie_01", "tie_02", "tie_03"]);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn exact_totals_past_the_window() {
    let d = tempfile::tempdir().unwrap();
    let rs = (0..25)
        .map(|i| {
            rec(
                &format!("w{i:03}"),
                i as u8,
                &format!("window filler common {i}"),
                "audio",
            )
        })
        .collect();
    let f = make(d.path(), rs, 1000);
    let s = serve_full(&f, search_cfg(), |c| c.torznab.max_window = 10).await;
    wait_ranked(&s, 1).await;
    let j = get(&s, "q=common&limit=5").await;
    assert_eq!(j.total, 25);
    assert_eq!(j.records.len(), 5);
    assert!(!j.total_is_lower_bound);
    assert_eq!(j.truncated, None);
    assert_eq!(j.counts.get("audio"), Some(&25));
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn mediatype_filter_keeps_all_counts() {
    let d = tempfile::tempdir().unwrap();
    let f = make(
        d.path(),
        vec![
            rec("m1", 1, "shadow one", "audio"),
            rec("m2", 2, "shadow two", "texts"),
            rec("m3", 3, "shadow three", "texts"),
            rec("m4", 4, "shadow four", ""),
        ],
        1000,
    );
    let s = serve_full(&f, search_cfg(), |_| {}).await;
    wait_ranked(&s, 1).await;
    let j = get(&s, "q=shadow&type=texts").await;
    let mut got = ids(&j);
    got.sort();
    assert_eq!(got, ["m2", "m3"]);
    assert_eq!(j.total, 2);
    assert_eq!(j.counts.get("audio"), Some(&1));
    assert_eq!(j.counts.get("texts"), Some(&2));
    assert_eq!(j.counts.get(""), Some(&1));
    let j = get(&s, "q=shadow&type=unclassified").await;
    assert_eq!(ids(&j), ["m4"]);
    assert_eq!(j.total, 1);
    assert_eq!(get(&s, "q=shadow&type=all").await.total, 4);
    assert_eq!(get(&s, "q=shadow&type=software").await.total, 0);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn exact_infohash_is_not_ranked() {
    let d = tempfile::tempdir().unwrap();
    let f = make(d.path(), shadow_records(), 1000);
    let s = serve_full(&f, search_cfg(), |_| {}).await;
    wait_ranked(&s, 1).await;
    let j = get(&s, &format!("q={}", "03".repeat(20))).await;
    assert_eq!(j.exact.as_deref(), Some("infohash"));
    assert!(!j.ranked);
    assert_eq!(j.search_sequence, None);
    assert_eq!(ids(&j), ["rec_c"]);
    let j = get(&s, "q=rec_b").await;
    assert_eq!(j.exact.as_deref(), Some("identifier"));
    assert!(!j.ranked);
    assert_eq!(j.search_sequence, None);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn deep_page() {
    let d = tempfile::tempdir().unwrap();
    let rs = (0..50_000u32)
        .map(|i| {
            rec(
                &format!("deep{i:06}"),
                i as u8,
                &format!("deep common {i}"),
                if i % 5 == 0 { "texts" } else { "audio" },
            )
        })
        .collect();
    let f = make(d.path(), rs, 1 << 20);
    let s = serve_full(&f, search_cfg(), |_| {}).await;
    wait_ranked(&s, 1).await;
    for q in [
        "q=common&offset=20000",
        "q=common&offset=9990&limit=11",
        "q=common&offset=18446744073709551615",
        "q=common&offset=18446744073709551600&limit=100",
    ] {
        let j = get(&s, q).await;
        assert!(j.records.is_empty(), "{q}");
        assert_eq!(j.total, 50_000, "{q}");
        assert_eq!(j.counts.get("texts"), Some(&10_000), "{q}");
        assert_eq!(j.counts.get("audio"), Some(&40_000), "{q}");
        assert_eq!(j.truncated.as_deref(), Some("depth"), "{q}");
        assert!(j.ranked);
    }
    // At the bound itself a page is still served.
    let j = get(&s, "q=common&offset=9990&limit=10").await;
    assert_eq!(j.records.len(), 10);
    assert_eq!(j.truncated, None);
    // A filtered deep page keeps the filtered total and all counts.
    let j = get(&s, "q=common&type=texts&offset=20000").await;
    assert_eq!((j.total, j.truncated.as_deref()), (10_000, Some("depth")));
    assert_eq!(j.counts.get("audio"), Some(&40_000));
    // Non-numeric offset is still a 400.
    let r = reqwest::get(url(&s, "/v1/search?q=common&offset=abc"))
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn scan_before_the_index_is_ready() {
    let d = tempfile::tempdir().unwrap();
    let rs = (0..25)
        .map(|i| {
            rec(
                &format!("w{i:03}"),
                i as u8,
                "window filler common",
                "audio",
            )
        })
        .collect();
    let f = make(d.path(), rs, 1000);
    let (hook, pause) = pause_at(|s| *s == Stage::Startup, |_| {});
    let s = serve_full(
        &f,
        SearchConfig {
            test_hook: Some(hook),
            ..search_cfg()
        },
        |c| c.torznab.max_window = 10,
    )
    .await;
    pause.reached().await;
    let j = get(&s, "q=common&limit=5").await;
    assert!(!j.ranked);
    assert_eq!(j.search_sequence, None);
    assert!(j.total_is_lower_bound);
    assert_eq!(j.truncated.as_deref(), Some("window"));
    pause.release();
    wait_ranked(&s, 1).await;
    let j = get(&s, "q=common&limit=5").await;
    assert!(j.ranked);
    assert_eq!(j.total, 25);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn changes_during_catch_up() {
    let d = tempfile::tempdir().unwrap();
    let mut f = make(
        d.path(),
        vec![
            rec("a_item", 1, "shadow alpha", "texts"),
            rec("b_item", 2, "shadow beta", "texts"),
            rec("c_item", 3, "shadow gamma", "texts"),
        ],
        1000,
    );
    let (hook, pause) = pause_at(|s| matches!(s, Stage::CatchUpApplied { .. }), |_| {});
    let s = serve_full(
        &f,
        SearchConfig {
            test_hook: Some(hook),
            ..search_cfg()
        },
        |_| {},
    )
    .await;
    wait_ranked(&s, 1).await;
    // n+1: A becomes audio with a new title, B is tombstoned, D is added.
    f.append_delta(vec![
        Entry::Live(rec("a_item", 1, "renamed alpha", "audio")),
        Entry::Tombstone("b_item".into()),
        Entry::Live(rec("d_item", 4, "shadow delta", "texts")),
    ])
    .unwrap();
    assert_eq!(
        s.state().reload().await,
        index_server::ReloadOutcome::Adopted { sequence: 2 }
    );
    pause.reached().await;
    // Ranked from sequence 1, hydrated from sequence 2.
    let (seq, j) = get_raw(&s, "q=shadow&type=texts").await;
    assert_eq!(seq, 2);
    assert_eq!(j.search_sequence, Some(1));
    assert!(j.ranked);
    assert_eq!(
        ids(&j),
        ["c_item"],
        "A changed type, B is gone, D not indexed yet"
    );
    assert_eq!(j.total, 3);
    assert_eq!(j.counts.get("texts"), Some(&3));
    assert_eq!(j.counts.len(), 1);
    // Unfiltered: A is returned with its current fields; the page is short.
    let j = get(&s, "q=shadow").await;
    let mut got = ids(&j);
    got.sort();
    assert_eq!(got, ["a_item", "c_item"]);
    let a = j.records.iter().find(|r| r.identifier == "a_item").unwrap();
    assert_eq!(
        (a.title.as_str(), a.mediatype.as_str()),
        ("renamed alpha", "audio")
    );
    assert_eq!(j.total, 3);
    // New titles are not searchable yet.
    assert_eq!(get(&s, "q=renamed").await.total, 0);
    assert_eq!(get(&s, "q=delta").await.total, 0);
    pause.release();
    wait_ranked(&s, 2).await;
    let j = get(&s, "q=shadow&type=texts").await;
    let mut got = ids(&j);
    got.sort();
    assert_eq!(got, ["c_item", "d_item"]);
    assert_eq!(j.total, 2);
    assert_eq!(j.search_sequence, Some(2));
    assert_eq!(ids(&get(&s, "q=renamed").await), ["a_item"]);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn one_edition_per_request() {
    let d = tempfile::tempdir().unwrap();
    let mut f = make(
        d.path(),
        vec![rec("x_item", 1, "shadow original", "audio")],
        1000,
    );
    let s = serve_full(&f, search_cfg(), |c| {
        c.torznab.max_concurrent_searches = 1;
    })
    .await;
    wait_ranked(&s, 1).await;
    let permit = s.state().torznab().test_hold_permit().await;
    let u = url(&s, "/v1/search?q=shadow");
    let req = tokio::spawn(async move {
        let r = reqwest::get(u).await.unwrap();
        let seq: u64 = r.headers()["x-manifest-sequence"]
            .to_str()
            .unwrap()
            .parse()
            .unwrap();
        (seq, r.json::<SearchJson>().await.unwrap())
    });
    let st = s.state().clone();
    eventually(30, "request queued", || st.torznab().waiting() == 1).await;
    // Sequence 2 and its index are adopted while the request waits.
    f.append_delta(live(vec![rec("x_item", 1, "shadow changed", "texts")]))
        .unwrap();
    s.state().reload().await;
    wait_ranked(&s, 2).await;
    drop(permit);
    let (seq, j) = req.await.unwrap();
    assert_eq!(seq, 1);
    assert_eq!(j.search_sequence, Some(1));
    assert_eq!(j.records.len(), 1);
    assert_eq!(j.records[0].title, "shadow original");
    assert_eq!(j.counts.get("audio"), Some(&1));
    // A new request sees sequence 2 throughout.
    let (seq, j) = get_raw(&s, "q=shadow").await;
    assert_eq!((seq, j.search_sequence), (2, Some(2)));
    assert_eq!(j.records[0].title, "shadow changed");
    s.shutdown().await.unwrap();
}

/// 3,000 matches whose 30 best (short titles) are spread over many chunks.
fn spread_records() -> Vec<Record> {
    (0..3000u32)
        .map(|i| {
            let title = if i % 100 == 0 {
                format!("shadow {i}")
            } else {
                format!(
                    "shadow {i} {}",
                    "with a long tail of other words to fill the chunk ".repeat(4)
                )
            };
            rec(&format!("sp{i:05}"), i as u8, &title, "audio")
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn budget_counts_page_reads_then_warm_repeat() {
    let d = tempfile::tempdir().unwrap();
    let f = make(d.path(), spread_records(), 1 << 20);
    let s = serve_full(&f, search_cfg(), |c| c.torznab.search_budget_chunks = 1).await;
    wait_ranked(&s, 1).await;
    let j = get(&s, "q=shadow").await;
    assert!(j.records.is_empty());
    assert_eq!(j.truncated.as_deref(), Some("budget"));
    assert!(j.ranked);
    // Cache hits are free: each repeat reads at most one new chunk, so the
    // same request eventually completes from the warm cache.
    let mut tries = 1;
    let j = loop {
        let j = get(&s, "q=shadow").await;
        tries += 1;
        if j.truncated.is_none() {
            break j;
        }
        assert_eq!(j.truncated.as_deref(), Some("budget"));
        assert!(tries < 60, "never warmed");
    };
    assert!(tries > 3, "page reads must be charged: done after {tries}");
    assert_eq!(j.records.len(), 25);
    assert_eq!(j.total, 3000);
    assert!(j.records.iter().all(|r| r.title.split(' ').count() == 2));
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn permit_held_through_hydration_on_disconnect() {
    let d = tempfile::tempdir().unwrap();
    let f = make(d.path(), shadow_records(), 1000);
    let (hook, pause) = pause_at(|s| *s == Stage::Hydrating, |_| {});
    let s = serve_full(
        &f,
        SearchConfig {
            test_hook: Some(hook),
            ..search_cfg()
        },
        |c| c.torznab.max_concurrent_searches = 1,
    )
    .await;
    wait_ranked(&s, 1).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(300))
        .build()
        .unwrap();
    let r = client.get(url(&s, "/v1/search?q=shadow")).send().await;
    assert!(r.is_err(), "the client gives up while hydration is paused");
    pause.reached().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let st = s.state().clone();
    assert_eq!(
        st.torznab().running(),
        1,
        "permit still held after disconnect"
    );
    pause.release();
    eventually(30, "permit released", || st.torznab().running() == 0).await;
    let j = get(&s, "q=shadow").await;
    assert_eq!(j.total, 3);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn busy_is_200_truncated_busy() {
    let d = tempfile::tempdir().unwrap();
    let f = make(d.path(), shadow_records(), 1000);
    let s = serve_full(&f, search_cfg(), |c| {
        c.torznab.max_concurrent_searches = 1;
        c.torznab.max_queued_searches = 0;
    })
    .await;
    wait_ranked(&s, 1).await;
    let permit = s.state().torznab().test_hold_permit().await;
    let j = get(&s, "q=shadow").await;
    assert_eq!(j.truncated.as_deref(), Some("busy"));
    assert!(j.records.is_empty());
    assert!(j.ranked);
    drop(permit);
    assert_eq!(get(&s, "q=shadow").await.truncated, None);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn record_decode_error_is_500() {
    let d = tempfile::tempdir().unwrap();
    // Each record fills most of a chunk, so record "cor_a" has chunk 0 to itself.
    let filler = |w: &str| format!("{w} {}", "padding words ".repeat(800));
    let f = make(
        d.path(),
        vec![
            rec(
                "cor_a",
                1,
                &format!("corrupt target {}", filler("x")),
                "texts",
            ),
            rec("cor_b", 2, &filler("other"), "texts"),
            rec("cor_c", 3, &filler("third"), "texts"),
        ],
        1000,
    );
    assert!(f.manifest.segments[0].chunks.len() >= 3);
    assert!(f.manifest.segments[0].dir_offset >= u64::from(CS));
    let s = serve_full(&f, search_cfg(), |_| {}).await;
    wait_ranked(&s, 1).await;
    // Corrupt chunk 0 of the pack on disk (the mapping sees it).
    let pack = index_server::store::pack_path(&f.dir, 1);
    {
        use std::io::{Seek, SeekFrom, Write};
        let mut fh = std::fs::OpenOptions::new().write(true).open(&pack).unwrap();
        fh.seek(SeekFrom::Start(200)).unwrap();
        fh.write_all(&[0xAB; 64]).unwrap();
        fh.sync_all().unwrap();
    }
    let r = reqwest::get(url(&s, "/v1/search?q=corrupt+target"))
        .await
        .unwrap();
    assert_eq!(r.status(), 500);
    let body: serde_json::Value = r.json().await.unwrap();
    assert!(
        body["error"].as_str().unwrap().contains("index error"),
        "{body}"
    );
    // A page that does not touch the bad chunk still answers.
    let j = get(&s, "q=third").await;
    assert_eq!(ids(&j), ["cor_c"]);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn indexing_off_scans_and_never_touches_the_search_dir() {
    let d = tempfile::tempdir().unwrap();
    let f = make(d.path(), shadow_records(), 1000);
    let s = serve_full(
        &f,
        SearchConfig {
            enabled: false,
            ..search_cfg()
        },
        |_| {},
    )
    .await;
    let j = get(&s, "q=shadow").await;
    assert!(!j.ranked);
    assert_eq!(j.search_sequence, None);
    // Scan order: ascending identifier.
    assert_eq!(ids(&j), ["rec_a", "rec_b", "rec_c"]);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(s.state().edition().ranked.is_none());
    assert!(!f.dir.join("search").exists());
    s.shutdown().await.unwrap();
    assert!(!f.dir.join("search").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn indexing_off_does_not_read_an_existing_search_dir() {
    let d = tempfile::tempdir().unwrap();
    let f = make(d.path(), shadow_records(), 1000);
    // A ready index from an earlier run with search on.
    let s = serve_full(&f, search_cfg(), |_| {}).await;
    wait_ranked(&s, 1).await;
    s.shutdown().await.unwrap();
    let before = std::fs::read_dir(f.dir.join("search").join("g-1"))
        .unwrap()
        .count();
    // Search off: the existing generation is neither opened nor changed.
    let s = serve_full(
        &f,
        SearchConfig {
            enabled: false,
            ..search_cfg()
        },
        |_| {},
    )
    .await;
    let j = get(&s, "q=shadow").await;
    assert!(!j.ranked);
    s.shutdown().await.unwrap();
    assert_eq!(
        std::fs::read_dir(f.dir.join("search").join("g-1"))
            .unwrap()
            .count(),
        before
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn library_search_relevance() {
    #[derive(serde::Deserialize)]
    struct Document {
        id: String,
        title: String,
        mediatype: Option<String>,
    }

    #[derive(serde::Deserialize)]
    struct Judgment {
        query: String,
        relevant: Vec<String>,
        within: usize,
        required_today: bool,
    }

    let docs: Vec<Document> =
        serde_json::from_str(include_str!("fixtures/library-search/records.json")).unwrap();
    let cases: Vec<Judgment> =
        serde_json::from_str(include_str!("fixtures/library-search/queries.json")).unwrap();
    let records = docs
        .iter()
        .enumerate()
        .map(|(i, doc)| {
            rec(
                &doc.id,
                u8::try_from(i).unwrap(),
                &doc.title,
                doc.mediatype.as_deref().unwrap_or("texts"),
            )
        })
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let fixture = make(dir.path(), records, 1000);
    let server = serve_full(&fixture, search_cfg(), |_| {}).await;
    wait_ranked(&server, 1).await;
    let client = reqwest::Client::new();
    let mut passed = 0;
    for case in &cases {
        assert!(!case.relevant.is_empty() && case.relevant.len() <= case.within);
        for id in &case.relevant {
            assert!(docs.iter().any(|doc| &doc.id == id), "unknown target {id}");
        }
        let page = client
            .get(url(&server, "/v1/search"))
            .query(&[("q", &case.query)])
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<SearchJson>()
            .await
            .unwrap();
        assert_eq!(page.truncated, None, "{}", case.query);
        let hits = ids(&page);
        let ranks: Vec<_> = case
            .relevant
            .iter()
            .map(|id| hits.iter().position(|h| *h == id).map(|i| i + 1))
            .collect();
        let satisfied = ranks.iter().all(|r| r.is_some_and(|n| n <= case.within));
        eprintln!(
            "{}: targets {:?}, ranks {:?}, cutoff {}",
            case.query, case.relevant, ranks, case.within
        );
        assert!(
            !case.required_today || satisfied,
            "baseline regression for {}",
            case.query
        );
        passed += usize::from(satisfied);
    }
    eprintln!("Relevance judgments satisfied: {passed}/{}", cases.len());
    server.shutdown().await.unwrap();
}
