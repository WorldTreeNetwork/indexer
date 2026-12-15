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
#[tokio::test(flavor="multi_thread", worker_threads=4)]
#[ignore = "bounded local 60 second experiment"]
async fn sustained_http_load() {
    let d = tempfile::tempdir().unwrap();
    let rs: Vec<_> = (0u32..10000).map(|i| {
        let mut r = record(&format!("load{i:06}"), 1, &format!("owl {} dusk topic{} {}", i, i%97, "owl ".repeat((i%7) as usize)), if i%3==0 {"audio"} else {"texts"});
        r.infohash[..4].copy_from_slice(&i.to_le_bytes()); r.size = i as u64 + 123; r
    }).collect();
    let (_, mut cfg) = fixture(d.path(), rs.clone(), true);
    cfg.search = search_cfg();
    cfg.torznab.max_concurrent_searches=2;
    cfg.torznab.max_queued_searches=0;
    source(cfg.library.source.as_ref().unwrap(), &rs, 1);
    let server = index_server::start(cfg.clone()).await.unwrap();
    wait_ranked(&server,1).await;
    library::tick(server.state(), library::now()-30, |_| Ok(())).unwrap();
    let base=format!("http://{}/v1/search",server.http_addr());
    let start=std::time::Instant::now();
    let mut tasks=Vec::new();
    for worker in 0..8 {
        let base=base.clone();
        tasks.push(tokio::spawn(async move {
            let client=reqwest::Client::builder().timeout(Duration::from_secs(5)).build().unwrap();
            let mut rows=Vec::new();
            while start.elapsed().as_secs()<60 {
                let t=std::time::Instant::now();
                let mode=if worker%2==0 {"library"} else {"title"};
                let response=client.get(&base).query(&[("q","owl dusk"),("mode",mode),("facets","language,year"),("limit","10"),("language","en"),("year","1979")]).send().await;
                let (status,trunc)=match response {Ok(r)=> {let status=r.status().as_u16(); let v=r.json::<Value>().await.unwrap_or(Value::Null); (status,v["truncated"].clone())},Err(_)=>(0,json!("transport"))};
                rows.push(json!([mode,t.elapsed().as_micros(),status,trunc]));
            }
            rows
        }));
    }
    tokio::time::sleep(Duration::from_secs(25)).await;
    source(cfg.library.source.as_ref().unwrap(), &rs, 2);
    let t=std::time::Instant::now();
    library::tick(server.state(),library::now(), |_| Ok(())).unwrap();
    eprintln!("refresh_ms={}",t.elapsed().as_millis());
    let mut rows=Vec::new(); for task in tasks {rows.extend(task.await.unwrap());}
    fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/spikes/library-http-load/requests.json"),serde_json::to_vec(&rows).unwrap()).unwrap();
    eprintln!("elapsed_s={} requests={}",start.elapsed().as_secs_f64(),rows.len());
    server.shutdown().await.unwrap();
}
