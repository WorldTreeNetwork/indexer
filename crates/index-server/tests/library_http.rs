mod common;
use common::{pause_at, search_cfg, wait_ranked};
use index_format::{Entry, Record};
use index_server::{
    library,
    ranked::Stage,
    testing::{test_key, Fixture},
    AppState, Config,
};
use library_format::{Field, Head, Row, SnapshotWriter};
use serde_json::{json, Value};
use std::{
    fs::{self, File},
    path::Path,
    time::Duration,
};
fn record(id: &str, h: u8, title: &str, media: &str) -> Record {
    Record {
        identifier: id.into(),
        infohash: [h; 20],
        title: title.into(),
        size: 123,
        mediatype: media.into(),
        collections: vec!["signed".into()],
    }
}
fn records() -> Vec<Record> {
    vec![
        record("one", 1, "Owl dusk", "audio"),
        record("three", 3, "Dusk", "texts"),
        record("two", 2, "Owl", "audio"),
    ]
}
fn source(dir: &Path, records: &[Record], gen: u64) {
    fs::create_dir_all(dir.join("snapshots")).unwrap();
    let sweep = format!("{gen:02x}");
    let file = format!("{sweep}.jsonl");
    let mut w =
        SnapshotWriter::new(File::create(dir.join("snapshots").join(&file)).unwrap()).unwrap();
    let mut rows = records.to_vec();
    rows.sort_by(|a, b| a.identifier.cmp(&b.identifier));
    for r in &rows {
        w.push(&Row {
            identifier: r.identifier.clone(),
            btih: r.infohash,
            source_updated: Field::default(),
            creator: Field::source(
                Some(&json!(["<b>Alice</b>", "Second", "Third", "Fourth"])),
                true,
            ),
            subject: Field::default(),
            date: Field::source(
                Some(&json!(if r.identifier == "three" {
                    "1980"
                } else {
                    "1979"
                })),
                true,
            ),
            language: Field::source(
                Some(&json!(if r.identifier == "three" {
                    "Arabic"
                } else {
                    "English"
                })),
                true,
            ),
            description: Field::description(Some(&json!("secret prose field; owls at dusk")), true),
        })
        .unwrap();
    }
    let (n, b, h) = w.finish().unwrap();
    let head = Head {
        version: 1,
        lineage: "a".into(),
        sweep,
        generation: gen,
        query: "*:*".into(),
        projection: "prose".into(),
        file,
        rows: n,
        bytes: b,
        sha256: h,
        counters: Default::default(),
    };
    fs::write(dir.join("library.json"), serde_json::to_vec(&head).unwrap()).unwrap();
}
fn fixture(dir: &Path, rs: Vec<Record>, enabled: bool) -> (Fixture, Config) {
    let f = Fixture::create(
        dir.join("data"),
        test_key(12),
        16384,
        10000,
        rs.into_iter().map(Entry::Live).collect(),
    )
    .unwrap();
    let mut cfg = Config::new(&f.dir, f.public_key());
    cfg.search.enabled = false;
    cfg.reload_interval = None;
    cfg.reload_on_sighup = false;
    if enabled {
        cfg.library.source = Some(dir.join("source"));
        cfg.library.settings.max_bytes = 100_000_000;
        cfg.library.settings.max_lag_secs = 600;
        cfg.library.settings.rebuild_secs = 1;
        cfg.library.settings.description = false;
    }
    (f, cfg)
}
struct Http {
    st: AppState,
    url: String,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Http {
    fn drop(&mut self) {
        self.task.abort();
    }
}
async fn serve(cfg: &Config, build: bool) -> Http {
    let st = AppState::from_config(cfg).unwrap();
    if build {
        assert!(library::tick(&st, library::now() - 30, |_| Ok(())).unwrap());
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = index_server::router(st.clone()).layer(axum::Extension(axum::extract::ConnectInfo(
        index_server::client_addr::ObservedPeer::new("127.0.0.1:12345".parse().unwrap(), false),
    )));
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    Http { st, url, task }
}
async fn get(h: &Http, pairs: &[(&str, &str)]) -> (u16, reqwest::header::HeaderMap, Value) {
    let r = reqwest::Client::new()
        .get(format!("{}/v1/search", h.url))
        .query(pairs)
        .send()
        .await
        .unwrap();
    let status = r.status().as_u16();
    let headers = r.headers().clone();
    let value = r.json().await.unwrap();
    (status, headers, value)
}
#[tokio::test]
async fn opt_in_outage_exact_and_defaults() {
    let d = tempfile::tempdir().unwrap();
    let (_, cfg) = fixture(d.path(), records(), false);
    let h = serve(&cfg, false).await;
    let (a, _, title) = get(&h, &[("q", "owl dusk")]).await;
    assert_eq!(a, 200);
    assert_eq!(title.as_object().unwrap().len(), 10);
    assert!(title.get("mode").is_none());
    assert_eq!(
        title,
        get(&h, &[("q", "owl dusk"), ("mode", "title"), ("year", "bad")])
            .await
            .2
    );
    let (s, headers, out) = get(&h, &[("mode", "library"), ("q", "owl dusk")]).await;
    assert_eq!(s, 503);
    assert_eq!(headers["cache-control"], "no-store");
    assert_eq!(headers["x-manifest-sequence"], "1");
    assert_eq!(out["error"], "library_unavailable");
    assert_eq!(out["retry"], "title");
    assert_eq!(out["reason"], "not_configured");
    assert!(out.get("records").is_none());
    for q in ["one", "0101010101010101010101010101010101010101"] {
        let (s, headers, out) = get(
            &h,
            &[
                ("mode", "library"),
                ("q", q),
                ("year", "1990"),
                ("language", "AR"),
            ],
        )
        .await;
        assert_eq!(s, 200);
        assert_eq!(headers["cache-control"], "no-cache");
        assert!(out["exact"].is_string());
        assert!(out["library"].is_null());
        assert_eq!(
            out["records"][0]["infohash"],
            "0101010101010101010101010101010101010101"
        );
    }
    let (_, _, empty) = get(&h, &[("mode", "library")]).await;
    assert!(empty["library"].is_null());
    assert_eq!(empty["total"], 0);
    assert_eq!(
        get(&h, &[("mode", "library"), ("q", "!!!"), ("year", "1979")])
            .await
            .0,
        400
    );
}
#[tokio::test]
async fn validation_is_mode_wide_and_normalized_echo_is_pinned() {
    let d = tempfile::tempdir().unwrap();
    let rs = records();
    let (_, cfg) = fixture(d.path(), rs.clone(), true);
    source(cfg.library.source.as_ref().unwrap(), &rs, 1);
    let h = serve(&cfg, true).await;
    for value in [
        "x".repeat(129),
        format!("{}all", " ".repeat(126)),
        "é".repeat(65),
    ] {
        for query in ["one", "", "owl dusk"] {
            let (s, headers, _) =
                get(&h, &[("mode", "library"), ("q", query), ("type", &value)]).await;
            assert_eq!(s, 400);
            assert_eq!(headers["cache-control"], "no-store");
        }
    }
    for value in ["x".repeat(128), "é".repeat(64)] {
        assert_eq!(
            get(&h, &[("mode", "library"), ("q", "one"), ("type", &value)])
                .await
                .0,
            200
        );
    }
    for (k, v) in [
        ("mode", "other"),
        ("year", ""),
        ("year", " "),
        ("year", "-"),
        ("year", "1980-1979"),
        ("year", "+1979"),
        ("year", "0"),
        ("language", ""),
        ("language", "EN,,AR"),
        ("offset", "no"),
        ("limit", "-1"),
    ] {
        let (s, headers, _) = get(&h, &[("mode", "library"), ("q", "one"), (k, v)]).await;
        assert_eq!(s, 400, "{k}={v}");
        assert_eq!(headers["cache-control"], "no-store");
    }
    let repeated = vec!["en"; 33].join(",");
    assert_eq!(
        get(
            &h,
            &[("mode", "library"), ("q", "one"), ("language", &repeated)]
        )
        .await
        .0,
        400
    );
    for (year, min, max) in [
        ("1979", 1979, 1979),
        ("1979-", 1979, 9999),
        ("-1980", 1, 1980),
        (" 001979 ", 1979, 1979),
    ] {
        let (s, _, out) = get(
            &h,
            &[
                ("mode", "library"),
                ("q", "owl dusk"),
                ("year", year),
                ("language", "EN,en,AR"),
                ("type", "unclassified"),
            ],
        )
        .await;
        assert_eq!(s, 200);
        assert_eq!(
            out["library"]["filters"],
            json!({"type":"","year":{"min":min,"max":max},"languages":["en","ar"]})
        );
    }
    let long = "x".repeat(4097);
    assert_eq!(get(&h, &[("mode", "library"), ("q", &long)]).await.0, 400);
}
#[tokio::test]
async fn context_filter_counts_paging_and_signed_identity() {
    let d = tempfile::tempdir().unwrap();
    let rs = records();
    let (_, cfg) = fixture(d.path(), rs.clone(), true);
    source(cfg.library.source.as_ref().unwrap(), &rs, 1);
    let h = serve(&cfg, true).await;
    let (s, _, out) = get(
        &h,
        &[
            ("mode", "library"),
            ("q", "alice owl dusk"),
            ("language", "EN"),
            ("year", "1979"),
            ("type", "audio"),
        ],
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(out["total"], 2);
    assert_eq!(out["counts"], json!({"audio":2}));
    if let Some(path) = std::env::var_os("LIBRARY_HTTP_EXAMPLE") {
        fs::write(path, serde_json::to_vec_pretty(&out).unwrap()).unwrap();
    }
    assert_eq!(out["library"]["strong_total"], 1);
    assert_eq!(out["library"]["weak_total"], 1);
    assert_eq!(out["records"][0]["identifier"], "one");
    assert_eq!(out["records"][0]["title"], "Owl dusk");
    assert_eq!(out["records"][0]["size"], 123);
    let c = &out["library"]["context"];
    assert_eq!(c[0]["tier"], "strong");
    assert_eq!(c[1]["tier"], "weak");
    assert_eq!(c[0]["creators"][0], "<b>Alice</b>");
    assert_eq!(c[0]["creators"].as_array().unwrap().len(), 3);
    assert_eq!(c[0]["creators_truncated"], true);
    assert_eq!(c[0]["year"], 1979);
    assert!(!out.to_string().contains("secret prose"));
    let identity = out["library"]["page_identity"].as_str().unwrap();
    for i in [0, 1] {
        let (_, _, page) = get(
            &h,
            &[
                ("mode", "library"),
                ("q", "alice owl dusk"),
                ("language", "en"),
                ("year", "1979"),
                ("type", "audio"),
                ("offset", &i.to_string()),
                ("limit", "1"),
                ("identity", identity),
            ],
        )
        .await;
        assert_eq!(page["records"][0], out["records"][i]);
        assert_eq!(page["total"], 2);
    }
    let (_, _, wrong) = get(
        &h,
        &[("mode", "library"), ("q", "owl dusk"), ("identity", "old")],
    )
    .await;
    assert_eq!(wrong["truncated"], "generation");
    assert_eq!(wrong["total"], 0);
    assert_eq!(wrong["ranked"], true);
    assert_eq!(wrong["search_sequence"], 1);
    assert!(wrong["records"].as_array().unwrap().is_empty());
}
#[tokio::test]
async fn reader_absence_staleness_and_depth_are_distinct() {
    let d = tempfile::tempdir().unwrap();
    let rs = records();
    let (_, mut cfg) = fixture(d.path(), rs.clone(), true);
    source(cfg.library.source.as_ref().unwrap(), &rs, 1);
    cfg.library.settings.max_lag_secs = 1;
    cfg.search.max_depth = 1;
    let h = serve(&cfg, false).await;
    let (_, _, out) = get(&h, &[("mode", "library"), ("q", "owl dusk")]).await;
    assert_eq!(out["reason"], "not_ready");
    library::tick(&h.st, library::now() - 30, |_| Ok(())).unwrap();
    let (_, _, out) = get(
        &h,
        &[
            ("mode", "library"),
            ("q", "owl dusk"),
            ("facets", "language,year"),
            ("offset", "1"),
            ("limit", "1"),
        ],
    )
    .await;
    assert_eq!(out["truncated"], "depth");
    assert_eq!(out["total"], 3);
    assert_eq!(out["ranked"], true);
    assert_eq!(out["search_sequence"], 1);
    assert!(out["records"].as_array().unwrap().is_empty());
    assert_eq!(
        out["library"]["facets"]["language"]["strong_total"],
        out["library"]["strong_total"]
    );
    assert!(out["library"]["facets"]["year"].is_object());
    fs::write(
        cfg.library.source.as_ref().unwrap().join("library.json"),
        b"broken",
    )
    .unwrap();
    assert!(library::tick(&h.st, library::now(), |_| Ok(())).is_err());
    assert_eq!(
        get(&h, &[("mode", "library"), ("q", "owl dusk")]).await.2["reason"],
        "stale"
    );
    assert_eq!(get(&h, &[("q", "owl dusk")]).await.0, 200);
}
#[tokio::test(flavor = "multi_thread")]
async fn shared_admission_survives_disconnect_and_generation_mismatch_needs_no_permit() {
    let d = tempfile::tempdir().unwrap();
    let rs = records();
    let (_, mut cfg) = fixture(d.path(), rs.clone(), true);
    source(cfg.library.source.as_ref().unwrap(), &rs, 1);
    let (hook, pause) = pause_at(|s| *s == Stage::Hydrating, |_| {});
    cfg.search.test_hook = Some(hook);
    cfg.torznab.max_concurrent_searches = 1;
    cfg.torznab.max_queued_searches = 0;
    let h = serve(&cfg, true).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(300))
        .build()
        .unwrap();
    let request = client.get(format!("{}/v1/search?mode=library&q=owl+dusk", h.url));
    let task = tokio::spawn(async move { request.send().await });
    pause.reached().await;
    assert!(task.await.unwrap().is_err());
    assert_eq!(h.st.torznab().running(), 1);
    let (_, _, busy) = get(&h, &[("mode", "library"), ("q", "owl dusk")]).await;
    assert_eq!(busy["truncated"], "busy");
    assert_eq!(busy["ranked"], false);
    assert_eq!(busy["total"], 0);
    assert!(busy["search_sequence"].is_null());
    assert!(busy["library"].is_null());
    let (_, _, changed) = get(
        &h,
        &[("mode", "library"), ("q", "owl dusk"), ("identity", "old")],
    )
    .await;
    assert_eq!(changed["truncated"], "generation");
    pause.release();
    common::eventually(10, "permit released", || h.st.torznab().running() == 0).await;
}
#[tokio::test]
async fn trailing_hydration_drops_deleted_retyped_and_rehashed_hits_without_refill() {
    let d = tempfile::tempdir().unwrap();
    let rs = records();
    let (mut f, cfg) = fixture(d.path(), rs.clone(), true);
    source(cfg.library.source.as_ref().unwrap(), &rs, 1);
    let h = serve(&cfg, true).await;
    let mut changed = rs[0].clone();
    changed.infohash = [99; 20];
    let mut retyped = rs[2].clone();
    retyped.mediatype = "movies".into();
    f.append_delta(vec![
        Entry::Live(changed),
        Entry::Tombstone("three".into()),
        Entry::Live(retyped),
    ])
    .unwrap();
    h.st.reload_blocking();
    let (s, _, out) = get(
        &h,
        &[("mode", "library"), ("q", "owl dusk"), ("type", "audio")],
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(out["total"], 2);
    assert_eq!(out["search_sequence"], 1);
    assert!(out["records"].as_array().unwrap().is_empty());
    assert!(out["library"]["context"].as_array().unwrap().is_empty());
    let (s, headers, exact) = get(&h, &[("mode", "library"), ("q", "one")]).await;
    assert_eq!(s, 200);
    assert_eq!(headers["x-manifest-sequence"], "2");
    assert_eq!(exact["records"][0]["infohash"], "63".repeat(20));
}
#[tokio::test(flavor = "multi_thread")]
async fn one_edition_and_generation_are_pinned_across_swap() {
    let d = tempfile::tempdir().unwrap();
    let rs = records();
    let (_, mut cfg) = fixture(d.path(), rs.clone(), true);
    let dir = cfg.library.source.as_ref().unwrap();
    source(dir, &rs, 1);
    let (hook, pause) = pause_at(|s| *s == Stage::Hydrating, |_| {});
    cfg.search.test_hook = Some(hook);
    let h = serve(&cfg, true).await;
    let old =
        h.st.edition()
            .library
            .as_ref()
            .unwrap()
            .generation()
            .to_owned();
    let url = format!("{}/v1/search?mode=library&q=owl+dusk", h.url);
    let request = tokio::spawn(async move {
        reqwest::get(url)
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    });
    pause.reached().await;
    source(dir, &rs, 2);
    library::tick(&h.st, library::now(), |_| Ok(())).unwrap();
    let new =
        h.st.edition()
            .library
            .as_ref()
            .unwrap()
            .generation()
            .to_owned();
    assert_ne!(old, new);
    pause.release();
    let out = request.await.unwrap();
    assert_eq!(out["library"]["generation"], old);
    let identity = out["library"]["page_identity"].as_str().unwrap();
    let (_, _, changed) = get(
        &h,
        &[
            ("mode", "library"),
            ("q", "owl dusk"),
            ("identity", identity),
        ],
    )
    .await;
    assert_eq!(changed["truncated"], "generation");
    assert_eq!(changed["library"]["generation"], new);
}
#[tokio::test]
async fn budget_discards_partial_records_and_context() {
    let d = tempfile::tempdir().unwrap();
    let rs: Vec<_> = (0..3000)
        .map(|i| {
            let title = if i % 100 == 0 {
                format!("shadow {i}")
            } else {
                format!(
                    "shadow {i} {}",
                    "long filler text around the match ".repeat(8)
                )
            };
            record(&format!("sp{i:05}"), (i % 250 + 1) as u8, &title, "audio")
        })
        .collect();
    let (_, mut cfg) = fixture(d.path(), rs.clone(), true);
    source(cfg.library.source.as_ref().unwrap(), &rs, 1);
    cfg.torznab.search_budget_chunks = 1;
    let h = serve(&cfg, true).await;
    let (s, _, out) = get(
        &h,
        &[
            ("mode", "library"),
            ("q", "shadow"),
            ("facets", "language,year"),
        ],
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(out["truncated"], "budget");
    assert_eq!(out["ranked"], false);
    assert!(out["records"].as_array().unwrap().is_empty());
    assert_eq!(out["total"], 0);
    assert!(out["library"].is_null());
    assert!(out["search_sequence"].is_null());
    assert_eq!(out["limit"], 25);
}
#[tokio::test]
async fn actual_server_hall_and_torznab_contracts_remain_unchanged() {
    let d = tempfile::tempdir().unwrap();
    let (_, mut cfg) = fixture(d.path(), records(), false);
    cfg.search = search_cfg();
    let s = index_server::start(cfg).await.unwrap();
    wait_ranked(&s, 1).await;
    let client = reqwest::Client::new();
    let base = format!("http://{}", s.http_addr());
    let title: Value = client
        .get(format!("{base}/v1/search?type=audio"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let lib: Value = client
        .get(format!("{base}/v1/search?mode=library&type=audio"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mut stripped = lib.clone();
    stripped.as_object_mut().unwrap().remove("mode");
    stripped.as_object_mut().unwrap().remove("library");
    assert_eq!(stripped, title);
    assert_eq!(lib["total"], 2);
    assert_eq!(lib["ranked"], false);
    let a = client
        .get(format!("{base}/api?t=search&q=owl"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let b = client
        .get(format!("{base}/api?t=search&q=owl&mode=library&year=bad"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_eq!(a, b);
    s.shutdown().await.unwrap();
}
#[tokio::test]
async fn description_terms_and_unbound_metadata_are_separate_from_signed_records() {
    let d = tempfile::tempdir().unwrap();
    let rs = records();
    let (_, mut cfg) = fixture(d.path(), rs.clone(), true);
    cfg.library.settings.description = true;
    let mut metadata = rs.clone();
    metadata[0].infohash = [99; 20];
    source(cfg.library.source.as_ref().unwrap(), &metadata, 1);
    let h = serve(&cfg, true).await;
    let (_, _, out) = get(&h, &[("mode", "library"), ("q", "owl dusk")]).await;
    let c = out["library"]["context"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["identifier"] == "one")
        .unwrap();
    assert_eq!(c["metadata"], "mismatch");
    assert!(c["creators"].as_array().unwrap().is_empty());
    assert!(c["year"].is_null());
    assert!(c["languages"].as_array().unwrap().is_empty());
    assert_eq!(out["records"][0]["infohash"], "01".repeat(20));
    let (_, _, desc) = get(&h, &[("mode", "library"), ("q", "secret")]).await;
    assert_eq!(desc["total"], 2);
    for context in desc["library"]["context"].as_array().unwrap() {
        assert_eq!(
            context["matched"],
            json!([{"term":"secret","fields":["description"]}])
        );
    }
    assert!(!desc.to_string().contains("prose field"));
    let (_, _, year) = get(&h, &[("mode", "library"), ("q", "1979")]).await;
    assert_eq!(year["total"], 1);
    assert_eq!(
        year["library"]["context"][0]["matched"],
        json!([{"term":"1979","fields":["year"]}])
    );
}
#[tokio::test]
async fn rollup_withdrawal_and_source_conflict_report_outage_while_title_works() {
    let d = tempfile::tempdir().unwrap();
    let rs = records();
    let (mut f, cfg) = fixture(d.path(), rs.clone(), true);
    let source_dir = cfg.library.source.as_ref().unwrap();
    source(source_dir, &rs, 1);
    let h = serve(&cfg, true).await;
    source(source_dir, &rs, 1); // identical rewrite is allowed
    assert!(!library::tick(&h.st, library::now(), |_| Ok(())).unwrap());
    let segs = index_server::testing::write_segments(
        &f.dir,
        f.cfg,
        f.next_seq(),
        rs.clone().into_iter().map(Entry::Live).collect(),
    )
    .unwrap();
    let (s, m) = f.successor(segs).unwrap();
    index_server::store::install_manifest(&f.dir, &s, &f.public_key()).unwrap();
    f.adopt(s, m);
    h.st.reload_blocking();
    assert_eq!(
        get(&h, &[("mode", "library"), ("q", "owl dusk")]).await.2["reason"],
        "not_ready"
    );
    assert_eq!(get(&h, &[("q", "owl dusk")]).await.0, 200);
    assert_eq!(
        get(&h, &[("mode", "library"), ("q", "one")]).await.2["exact"],
        "identifier"
    );
    library::tick(&h.st, library::now(), |_| Ok(())).unwrap();
    let mut changed = rs;
    changed[0].infohash = [77; 20];
    source(source_dir, &changed, 1);
    assert!(library::tick(&h.st, library::now(), |_| Ok(())).is_err());
    assert_eq!(
        get(&h, &[("mode", "library"), ("q", "owl dusk")]).await.2["reason"],
        "stale"
    );
}
#[tokio::test]
async fn facets_are_opt_in_bounded_and_keep_bypass_contracts() {
    let d = tempfile::tempdir().unwrap();
    let rs = records();
    let (_, mut cfg) = fixture(d.path(), rs.clone(), true);
    cfg.library.facet_max_docs = 2;
    source(cfg.library.source.as_ref().unwrap(), &rs, 1);
    let h = serve(&cfg, true).await;
    let (_, _, plain) = get(
        &h,
        &[("mode", "library"), ("q", "owl dusk"), ("language", "en")],
    )
    .await;
    assert!(plain["library"].get("facets").is_none());
    let (_, _, out) = get(
        &h,
        &[
            ("mode", "library"),
            ("q", "owl dusk"),
            ("language", "en"),
            ("facets", "YEAR,language,year"),
        ],
    )
    .await;
    let mut stripped = out.clone();
    stripped["library"]
        .as_object_mut()
        .unwrap()
        .remove("facets");
    assert_eq!(stripped, plain);
    assert_eq!(out["library"]["facets"]["limit"], 2);
    assert_eq!(out["library"]["facets"]["language"]["strong_total"], 1);
    assert_eq!(out["library"]["facets"]["language"]["weak_total"], 2);
    for offset in ["0", "1"] {
        let (_, _, page) = get(
            &h,
            &[
                ("mode", "library"),
                ("q", "owl dusk"),
                ("language", "en"),
                ("facets", "year,language"),
                ("offset", offset),
                ("limit", "1"),
            ],
        )
        .await;
        assert_eq!(page["library"]["facets"], out["library"]["facets"]);
    }
    let (_, _, generation) = get(
        &h,
        &[
            ("mode", "library"),
            ("q", "owl dusk"),
            ("facets", "year"),
            ("identity", "old"),
        ],
    )
    .await;
    assert!(generation["library"]["facets"].is_null());
    for q in ["one", ""] {
        assert!(
            get(&h, &[("mode", "library"), ("q", q), ("facets", "year")])
                .await
                .2["library"]
                .is_null()
        );
        assert_eq!(
            get(&h, &[("mode", "library"), ("q", q), ("facets", "bad")])
                .await
                .0,
            400
        );
    }
    let long = "x".repeat(80);
    for filters in [vec![], vec![("language", "fr"), ("year", "1979")]] {
        let mut pairs = vec![
            ("mode", "library"),
            ("q", long.as_str()),
            ("facets", "language,year"),
        ];
        pairs.extend(filters);
        let (s, _, empty) = get(&h, &pairs).await;
        assert_eq!(s, 200);
        assert_eq!(empty["total"], 0);
        for dim in ["language", "year"] {
            assert_eq!(empty["library"]["facets"][dim]["strong_total"], 0);
            assert_eq!(empty["library"]["facets"][dim]["weak_total"], 0);
            assert_eq!(empty["library"]["facets"][dim]["unknown"], 0);
        }
    }
    let mut changed = cfg.clone();
    changed.library.facet_max_docs = 0;
    let another = serve(&changed, false).await;
    let token =
        h.st.edition()
            .library
            .as_ref()
            .unwrap()
            .generation()
            .to_owned();
    assert!(!library::tick(&another.st, library::now(), |_| Ok(())).unwrap());
    assert_eq!(
        another.st.edition().library.as_ref().unwrap().generation(),
        token
    ); // reuse existing generation, no setting-driven rebuild
    let (_, _, too_broad) = get(
        &another,
        &[
            ("mode", "library"),
            ("q", "owl dusk"),
            ("facets", "year,language"),
        ],
    )
    .await;
    assert!(too_broad["library"]["facets"]["year"].is_null());
    assert!(too_broad["library"]["facets"]["language"].is_null());
}
