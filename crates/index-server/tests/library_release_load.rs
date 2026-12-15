mod common;
use common::{search_cfg, wait_ranked};
use index_format::{Entry, Record};
use index_server::{
    library,
    testing::{test_key, Fixture},
    Config,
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
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "bounded local 60 second experiment"]
async fn sustained_http_load() {
    let d = tempfile::tempdir().unwrap();
    let rs: Vec<_> = (0u32..10000)
        .map(|i| {
            let mut r = record(
                &format!("load{i:06}"),
                1,
                &format!(
                    "owl {} dusk topic{} {}",
                    i,
                    i % 97,
                    "owl ".repeat((i % 7) as usize)
                ),
                if i % 3 == 0 { "audio" } else { "texts" },
            );
            r.infohash[..4].copy_from_slice(&i.to_le_bytes());
            r.size = i as u64 + 123;
            r
        })
        .collect();
    let (_, mut cfg) = fixture(d.path(), rs.clone(), true);
    cfg.search = search_cfg();
    cfg.torznab.max_concurrent_searches = 2;
    cfg.torznab.max_queued_searches = 0;
    source(cfg.library.source.as_ref().unwrap(), &rs, 1);
    let server = index_server::start(cfg.clone()).await.unwrap();
    wait_ranked(&server, 1).await;
    library::tick(server.state(), library::now() - 30, |_| Ok(())).unwrap();
    let base = format!("http://{}/v1/search", server.http_addr());
    let start = std::time::Instant::now();
    let mut tasks = Vec::new();
    for worker in 0..8 {
        let base = base.clone();
        tasks.push(tokio::spawn(async move {
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(5))
                .build()
                .unwrap();
            let mut rows = Vec::new();
            while start.elapsed().as_secs() < 60 {
                let t = std::time::Instant::now();
                let mode = if worker % 2 == 0 { "library" } else { "title" };
                let response = client
                    .get(&base)
                    .query(&[
                        ("q", "owl dusk"),
                        ("mode", mode),
                        ("facets", "language,year"),
                        ("limit", "10"),
                        ("language", "en"),
                        ("year", "1979"),
                    ])
                    .send()
                    .await;
                let (status, trunc) = match response {
                    Ok(r) => {
                        let status = r.status().as_u16();
                        let v = r.json::<Value>().await.unwrap_or(Value::Null);
                        (status, v["truncated"].clone())
                    }
                    Err(_) => (0, json!("transport")),
                };
                rows.push(json!([mode, t.elapsed().as_micros(), status, trunc]));
            }
            rows
        }));
    }
    tokio::time::sleep(Duration::from_secs(25)).await;
    source(cfg.library.source.as_ref().unwrap(), &rs, 2);
    let t = std::time::Instant::now();
    library::tick(server.state(), library::now(), |_| Ok(())).unwrap();
    eprintln!("refresh_ms={}", t.elapsed().as_millis());
    let mut rows = Vec::new();
    for task in tasks {
        rows.extend(task.await.unwrap());
    }
    fs::write(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/spikes/library-http-load/requests.json"
        ),
        serde_json::to_vec(&rows).unwrap(),
    )
    .unwrap();
    eprintln!(
        "elapsed_s={} requests={}",
        start.elapsed().as_secs_f64(),
        rows.len()
    );
    server.shutdown().await.unwrap();
}

fn atomic_head(dir: &Path, bytes: &[u8]) {
    fs::write(dir.join("head.tmp"), bytes).unwrap();
    fs::rename(dir.join("head.tmp"), dir.join("library.json")).unwrap();
}
fn diverse_source(dir: &Path, rs: &[Record], generation: u64) {
    fs::create_dir_all(dir.join("snapshots")).unwrap();
    let file = format!("{generation:02x}.jsonl");
    let mut writer =
        SnapshotWriter::new(File::create(dir.join("snapshots").join(&file)).unwrap()).unwrap();
    for (i, r) in rs.iter().enumerate() {
        writer
            .push(&Row {
                identifier: r.identifier.clone(),
                btih: r.infohash,
                source_updated: Field::default(),
                creator: Field::source(
                    Some(&json!(format!("Creator{} revision{}", i % 31, generation))),
                    true,
                ),
                subject: Field::source(Some(&json!(format!("topic{}", i % 19))), true),
                date: Field::source(Some(&json!((1950 + i % 75).to_string())), true),
                language: Field::source(
                    Some(&json!(["English", "Arabic", "French", "German"][i % 4])),
                    true,
                ),
                description: Field::description(
                    Some(&json!(format!(
                        "history landscape {}",
                        "owl ".repeat(i % 9)
                    ))),
                    true,
                ),
            })
            .unwrap();
    }
    let (rows, bytes, sha256) = writer.finish().unwrap();
    let head = Head {
        version: 1,
        lineage: "paced".into(),
        sweep: format!("{generation:02x}"),
        generation,
        query: "*:*".into(),
        projection: "prose".into(),
        file,
        rows,
        bytes,
        sha256,
        counters: Default::default(),
    };
    atomic_head(dir, &serde_json::to_vec(&head).unwrap());
}
fn disk_bytes(dir: &Path) -> u64 {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let p = e.unwrap().path();
            if p.is_dir() {
                disk_bytes(&p)
            } else {
                fs::metadata(p).unwrap().len()
            }
        })
        .sum()
}
fn output(name: &str, value: &Value) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/spikes/library-http-load")
        .join(name);
    fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
}
async fn fetch(base: &str, pairs: &[(&str, &str)]) -> Value {
    let r = reqwest::Client::new()
        .get(base)
        .query(pairs)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    r.json().await.unwrap()
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "paced 65 second local experiment"]
async fn paced_http_load() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().to_owned();
    let monitoring = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let flag = monitoring.clone();
    let sampler = std::thread::spawn(move || {
        let mut samples = Vec::new();
        while flag.load(std::sync::atomic::Ordering::Relaxed) {
            samples.push(json!({"disk_bytes":disk_bytes(&root),"status":fs::read_to_string("/proc/self/status").unwrap(),"stat":fs::read_to_string("/proc/self/stat").unwrap(),"loadavg":fs::read_to_string("/proc/loadavg").unwrap()}));
            std::thread::sleep(Duration::from_millis(200));
        }
        samples
    });
    let rs: Vec<_> = (0u32..10000)
        .map(|i| {
            let mut r = record(
                &format!("paced{i:06}"),
                1,
                &format!(
                    "owl dusk topic{} {}",
                    i % 97,
                    "landscape ".repeat((i % 7) as usize)
                ),
                if i % 3 == 0 { "audio" } else { "texts" },
            );
            r.infohash[..4].copy_from_slice(&i.to_le_bytes());
            r
        })
        .collect();
    let (_, mut cfg) = fixture(d.path(), rs.clone(), true);
    cfg.search = search_cfg();
    cfg.library.settings.description = true;
    let src = cfg.library.source.as_ref().unwrap();
    diverse_source(src, &rs, 1);
    let retained = fs::read(src.join("library.json")).unwrap();
    let server = index_server::start(cfg.clone()).await.unwrap();
    wait_ranked(&server, 1).await;
    library::tick(server.state(), library::now() - 30, |_| Ok(())).unwrap();
    let base = format!("http://{}/v1/search", server.http_addr());
    let pairs = [
        ("mode", "library"),
        ("q", "owl dusk"),
        ("language", "en"),
        ("year", "1960-2000"),
        ("limit", "10"),
    ];
    let first = fetch(&base, &pairs).await;
    assert!(first["records"].as_array().unwrap().len() == 10);
    let old = first["library"]["page_identity"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut next = pairs.to_vec();
    next.extend([("offset", "10"), ("identity", old.as_str())]);
    let page = fetch(&base, &next).await;
    assert_eq!(page["records"].as_array().unwrap().len(), 10);
    for a in first["records"].as_array().unwrap() {
        for b in page["records"].as_array().unwrap() {
            assert_ne!(a["identifier"], b["identifier"]);
        }
    }
    let start = std::time::Instant::now();
    let mut tasks = Vec::new();
    for worker in 0..4 {
        let base = base.clone();
        tasks.push(tokio::spawn(async move {
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(5))
                .build()
                .unwrap();
            let mut interval = tokio::time::interval(Duration::from_millis(250));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut rows = Vec::new();
            let mut n = 0;
            while start.elapsed() < Duration::from_secs(65) {
                interval.tick().await;
                let mode = if worker % 2 == 0 { "library" } else { "title" };
                let query = if n % 2 == 0 { "owl dusk" } else { "topic7" };
                n += 1;
                let t = std::time::Instant::now();
                let r = client
                    .get(&base)
                    .query(&[
                        ("mode", mode),
                        ("q", query),
                        ("language", "en"),
                        ("year", "1960-2000"),
                        ("facets", "language,year"),
                        ("limit", "10"),
                    ])
                    .send()
                    .await;
                let (status, v) = match r {
                    Ok(r) => {
                        let status = r.status().as_u16();
                        (status, r.json::<Value>().await.unwrap_or(Value::Null))
                    }
                    Err(_) => (0, Value::Null),
                };
                let valid =
                    v["records"].is_array() && v["total"].is_number() && v["truncated"].is_null();
                let useful = valid && !v["records"].as_array().unwrap().is_empty();
                rows.push(json!([
                    mode,
                    query,
                    t.elapsed().as_micros(),
                    status,
                    v["truncated"],
                    valid,
                    useful
                ]));
            }
            rows
        }));
    }
    tokio::time::sleep(Duration::from_secs(25)).await;
    diverse_source(src, &rs, 2);
    let t = std::time::Instant::now();
    assert!(library::tick(server.state(), library::now(), |_| Ok(())).unwrap());
    let refresh_ms = t.elapsed().as_millis();
    let mismatch = fetch(&base, &next).await;
    assert_eq!(mismatch["truncated"], "generation");
    assert!(mismatch["records"].as_array().unwrap().is_empty());
    tokio::time::sleep(Duration::from_secs(10)).await;
    atomic_head(src, &retained);
    let t = std::time::Instant::now();
    assert!(!library::tick(server.state(), library::now(), |_| Ok(())).unwrap());
    let rollback_ms = t.elapsed().as_millis();
    let restored = fetch(&base, &pairs).await;
    assert_eq!(restored["library"]["page_identity"], old);
    let mut rows = Vec::new();
    for task in tasks {
        rows.extend(task.await.unwrap());
    }
    let elapsed = start.elapsed().as_secs_f64();
    assert!(rows
        .iter()
        .all(|r| r[5] == true && r[6] == true && r[3] == 200));
    server.shutdown().await.unwrap();
    // A fresh AppState gives hydration an empty process-local chunk cache.
    let mut low = cfg.clone();
    low.torznab.search_budget_chunks = 1;
    let state = index_server::AppState::from_config(&low).unwrap();
    library::tick(&state, library::now(), |_| Ok(())).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1/search", listener.local_addr().unwrap());
    let app = index_server::router(state).layer(axum::Extension(axum::extract::ConnectInfo(
        index_server::client_addr::ObservedPeer::new("127.0.0.1:12345".parse().unwrap(), false),
    )));
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let budget = fetch(
        &url,
        &[("mode", "library"), ("q", "owl dusk"), ("limit", "100")],
    )
    .await;
    assert_eq!(budget["truncated"], "budget");
    assert_eq!(budget["total"], 0);
    assert!(budget["records"].as_array().unwrap().is_empty());
    task.abort();
    monitoring.store(false, std::sync::atomic::Ordering::Relaxed);
    let samples = sampler.join().unwrap();
    output(
        "paced-v1.json",
        &json!({"elapsed_s":elapsed,"rows":rows,"resources":samples,"refresh_ms":refresh_ms,"rollback_ms":rollback_ms,"page0":first,"page1":page,"old_identity":mismatch,"restored":restored,"budget":budget,"max_bytes":cfg.library.settings.max_bytes,"concurrent_default":cfg.torznab.max_concurrent_searches,"queue_default":cfg.torznab.max_queued_searches}),
    );
}
