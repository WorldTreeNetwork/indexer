use index_format::{Entry, Record};
use index_server::{
    library,
    testing::{test_key, Fixture},
    AppState, Config,
};
use library_format::{Field, Head, Row, SnapshotWriter};
use serde_json::json;
use std::{
    fs::{self, File},
    path::Path,
    process::{Command, Stdio},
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

struct Child(std::process::Child);
impl Drop for Child {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "starts bounded local Vite and Chromium; requires bun and Playwright"]
async fn real_website_library_journey() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for outage in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let rs: Vec<_> = (0..40)
            .map(|i| record(&format!("edition-{i:02}"), i + 1, "Owl anthology", "texts"))
            .collect();
        source(&tmp.path().join("source"), &rs, 1);
        // Four equal quadrants: language and year independently select half.
        let file = tmp.path().join("source/snapshots/01.jsonl");
        let mut writer = SnapshotWriter::new(File::create(&file).unwrap()).unwrap();
        for (i, r) in rs.iter().enumerate() {
            writer
                .push(&Row {
                    identifier: r.identifier.clone(),
                    btih: r.infohash,
                    source_updated: Field::default(),
                    creator: Field::source(Some(&json!("Alice")), true),
                    subject: Field::default(),
                    date: Field::source(
                        Some(&json!(if i % 4 < 2 { "1979" } else { "1980" })),
                        true,
                    ),
                    language: Field::source(
                        Some(&json!(if i % 2 == 0 { "English" } else { "Arabic" })),
                        true,
                    ),
                    description: Field::default(),
                })
                .unwrap();
        }
        let (n, b, h) = writer.finish().unwrap();
        let headpath = tmp.path().join("source/library.json");
        let mut head: Head = serde_json::from_slice(&fs::read(&headpath).unwrap()).unwrap();
        head.rows = n;
        head.bytes = b;
        head.sha256 = h;
        fs::write(headpath, serde_json::to_vec(&head).unwrap()).unwrap();
        let (_f, cfg) = fixture(tmp.path(), rs, !outage);
        let st = AppState::from_config(&cfg).unwrap();
        if !outage {
            assert!(library::tick(&st, library::now() - 30, |_| Ok(())).unwrap());
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream = format!("http://{}", listener.local_addr().unwrap());
        let app = index_server::router(st).layer(axum::Extension(axum::extract::ConnectInfo(
            index_server::client_addr::ObservedPeer::new("127.0.0.1:12345".parse().unwrap(), false),
        )));
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let port_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = port_listener.local_addr().unwrap().port();
        drop(port_listener);
        let base = format!("http://127.0.0.1:{port}");
        let log = File::create(root.join(format!(
            "docs/spikes/library-release/vite-{}.log",
            if outage { "outage" } else { "ready" }
        )))
        .unwrap();
        let mut vite = Child(
            Command::new("node")
                .args([
                    "node_modules/vite/bin/vite.js",
                    "--host",
                    "127.0.0.1",
                    "--port",
                    &port.to_string(),
                    "--strictPort",
                ])
                .current_dir(&root)
                .env("CATALOG_UPSTREAM", &upstream)
                .stdout(Stdio::from(log.try_clone().unwrap()))
                .stderr(Stdio::from(log))
                .spawn()
                .unwrap(),
        );
        let client = reqwest::Client::new();
        let mut ready = false;
        for _ in 0..120 {
            assert!(vite.0.try_wait().unwrap().is_none(), "Vite exited");
            if client.get(&base).send().await.is_ok() {
                ready = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        assert!(ready, "Vite readiness timeout");
        let output = tokio::task::spawn_blocking({
            let root = root.clone();
            move || {
                Command::new("timeout")
                    .args(["120", "bun", "docs/spikes/library-release/ui-journey.mjs"])
                    .current_dir(root)
                    .env("UI_BASE", base)
                    .env("OUTAGE", if outage { "1" } else { "0" })
                    .output()
                    .unwrap()
            }
        })
        .await
        .unwrap();
        println!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        server.abort();
        assert!(output.status.success(), "Chromium journey failed");
    }
}
