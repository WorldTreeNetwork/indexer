//! `GET /v1/search` over real HTTP. Contract:
//! openspec/changes/add-serve-json-search/.

mod common;

use common::*;
use index_format::Record;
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
        collections: vec!["oldtimeradio".into()],
    }
}

fn fixture(dir: &std::path::Path) -> Fixture {
    let mut rs = vec![
        rec(
            "otr_shadow_e001",
            1,
            "The Shadow: Death House Rescue",
            "audio",
        ),
        rec("otr_shadow_e002", 2, "The Shadow: Silent Avenger", "audio"),
        rec("shadow_book", 3, "In the Shadow of the Moon", "texts"),
        rec("misc_upload", 4, "Shadow puppets", ""),
        rec("nosferatu_1922", 5, "Nosferatu", "movies"),
    ];
    // Twenty more matches for the window test, in their own identifier range.
    for i in 0..20u8 {
        rs.push(rec(
            &format!("w{i:03}"),
            100 + i,
            "window filler common",
            "audio",
        ));
    }
    rs.sort_by(|a, b| a.identifier.cmp(&b.identifier));
    Fixture::create(dir, test_key(9), CS, 1000, live(rs)).unwrap()
}

/// A server whose ranked index is ready (the default search path).
async fn serve_with(f: &Fixture, window: usize) -> RunningServer {
    let s = serve_cfg(f, window, search_cfg()).await;
    wait_ranked(&s, 1).await;
    s
}

/// A server with search indexing off: `/v1/search` is the title scan.
async fn serve_scan(f: &Fixture, window: usize) -> RunningServer {
    let off = index_server::ranked::SearchConfig {
        enabled: false,
        ..search_cfg()
    };
    serve_cfg(f, window, off).await
}

async fn serve_cfg(
    f: &Fixture,
    window: usize,
    search: index_server::ranked::SearchConfig,
) -> RunningServer {
    let mut cfg = Config {
        reload_interval: None,
        reload_on_sighup: false,
        ..Config::new(&f.dir, f.public_key())
    };
    cfg.torznab.max_window = window;
    cfg.search = search;
    start(cfg).await.unwrap()
}

async fn get(s: &RunningServer, q: &str) -> SearchJson {
    let r = reqwest::get(url(s, &format!("/v1/search?{q}")))
        .await
        .unwrap();
    assert_eq!(r.status(), 200, "{q}");
    assert_eq!(r.headers()["x-manifest-sequence"], "1");
    r.json().await.unwrap()
}

fn ids(j: &SearchJson) -> Vec<&str> {
    j.records.iter().map(|r| r.identifier.as_str()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn scan_pages_in_identifier_order() {
    let d = tempfile::tempdir().unwrap();
    let s = serve_scan(&fixture(d.path()), 1000).await;
    let j = get(&s, "q=shadow&limit=2").await;
    assert!(!j.ranked);
    assert_eq!(j.search_sequence, None);
    assert_eq!(ids(&j), ["misc_upload", "otr_shadow_e001"]);
    assert_eq!(j.total, 4);
    assert!(!j.total_is_lower_bound);
    assert_eq!(j.truncated, None);
    assert_eq!(j.exact, None);
    assert_eq!(j.counts.get("audio"), Some(&2));
    assert_eq!(j.counts.get("texts"), Some(&1));
    assert_eq!(j.counts.get(""), Some(&1));
    let j = get(&s, "q=shadow&limit=2&offset=2").await;
    assert_eq!(ids(&j), ["otr_shadow_e002", "shadow_book"]);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn ranked_title_search_pages_by_relevance() {
    let d = tempfile::tempdir().unwrap();
    let s = serve_with(&fixture(d.path()), 1000).await;
    let j = get(&s, "q=shadow&limit=2").await;
    assert!(j.ranked);
    assert_eq!(j.search_sequence, Some(1));
    // BM25 over title and identifier components (shorter fields score
    // higher), not identifier order.
    assert_eq!(ids(&j), ["otr_shadow_e002", "shadow_book"]);
    assert_eq!(j.total, 4);
    assert!(!j.total_is_lower_bound);
    assert_eq!(j.truncated, None);
    assert_eq!(j.counts.get("audio"), Some(&2));
    assert_eq!(j.counts.get("texts"), Some(&1));
    assert_eq!(j.counts.get(""), Some(&1));
    let j2 = get(&s, "q=shadow&limit=2&offset=2").await;
    let mut all: Vec<&str> = ids(&j).into_iter().chain(ids(&j2)).collect();
    all.sort();
    assert_eq!(
        all,
        [
            "misc_upload",
            "otr_shadow_e001",
            "otr_shadow_e002",
            "shadow_book"
        ]
    );
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn type_filter_keeps_window_counts() {
    let d = tempfile::tempdir().unwrap();
    let s = serve_with(&fixture(d.path()), 1000).await;
    let j = get(&s, "q=shadow&type=texts").await;
    assert_eq!(ids(&j), ["shadow_book"]);
    assert_eq!(j.total, 1);
    assert_eq!(j.counts.get("audio"), Some(&2));
    let j = get(&s, "q=shadow&type=unclassified").await;
    assert_eq!(ids(&j), ["misc_upload"]);
    let j = get(&s, "q=shadow&type=all").await;
    assert_eq!(j.total, 4);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn exact_infohash_and_identifier() {
    let d = tempfile::tempdir().unwrap();
    let s = serve_with(&fixture(d.path()), 1000).await;
    let j = get(&s, &format!("q={}", "05".repeat(20))).await;
    assert_eq!(j.exact.as_deref(), Some("infohash"));
    assert_eq!(ids(&j), ["nosferatu_1922"]);
    let j = get(&s, "q=otr_shadow_e002").await;
    assert_eq!(j.exact.as_deref(), Some("identifier"));
    assert_eq!(ids(&j), ["otr_shadow_e002"]);
    // One word that is not an identifier falls through to title search.
    let j = get(&s, "q=nosferatu").await;
    assert_eq!(j.exact, None);
    assert_eq!(ids(&j), ["nosferatu_1922"]);
    // An unknown infohash is an exact lookup with nothing found.
    let j = get(&s, &format!("q={}", "ee".repeat(20))).await;
    assert_eq!(j.exact.as_deref(), Some("infohash"));
    assert_eq!(j.total, 0);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn empty_query_and_limits() {
    let d = tempfile::tempdir().unwrap();
    let s = serve_with(&fixture(d.path()), 1000).await;
    let j = get(&s, "q=").await;
    assert_eq!(j.total, 0);
    assert!(j.records.is_empty());
    let j = get(&s, "q=common&limit=500").await;
    assert_eq!(j.limit, 100);
    assert_eq!(j.records.len(), 20);
    let r = reqwest::get(url(&s, "/v1/search?q=shadow&offset=-1"))
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn window_gives_a_lower_bound() {
    let d = tempfile::tempdir().unwrap();
    let s = serve_scan(&fixture(d.path()), 10).await;
    let j = get(&s, "q=common&limit=5").await;
    assert_eq!(j.records.len(), 5);
    assert_eq!(j.total, 10);
    assert!(j.total_is_lower_bound);
    assert_eq!(j.truncated.as_deref(), Some("window"));
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn cors_is_open() {
    let d = tempfile::tempdir().unwrap();
    let s = serve_with(&fixture(d.path()), 1000).await;
    let r = reqwest::Client::new()
        .get(url(&s, "/v1/search?q=shadow"))
        .header("origin", "http://archbox.local:5174")
        .send()
        .await
        .unwrap();
    assert_eq!(r.headers()["access-control-allow-origin"], "*");
    s.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn catalog_summary_matches_manifest() {
    use index_server::http::CatalogJson;
    let d = tempfile::tempdir().unwrap();
    let f = fixture(d.path());
    let s = serve_with(&f, 1000).await;
    let r = reqwest::get(url(&s, "/v1/catalog")).await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["x-manifest-sequence"], "1");
    let c: CatalogJson = r.json().await.unwrap();
    assert_eq!(c.sequence, f.manifest.sequence);
    assert_eq!(c.entries, 25);
    assert_eq!(c.segments.len(), f.manifest.segments.len());
    assert_eq!(c.segments[0].first, "misc_upload");
    assert_eq!(c.chunk_size, CS);
    assert_eq!(c.publisher.len(), 64);
    assert_eq!(c.chunks, f.manifest.chunk_refs().count());
    s.shutdown().await.unwrap();
}
