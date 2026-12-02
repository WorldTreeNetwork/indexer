#![cfg(feature = "native-peer")]
//! Browser and native peers trade chunks. The browser is the WebRTC answerer
//! in the first phase and the offerer in the second. A chunk neither holds
//! comes from `GET /chunks/{root}`.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Path, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use index_format::{ChunkId, Entry, VerifyingKey};
use index_server::testing::{synthetic_records, test_key, Fixture};
use index_server::{AppState, Config};
use mesh_transport::native::{self, Live, Opts};
use tokio::sync::watch;
use tokio::task::LocalSet;

fn live_entries(records: Vec<index_format::Record>) -> Vec<Entry> {
    records.into_iter().map(Entry::Live).collect()
}

fn init_log() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter("mesh_transport=debug")
        .with_test_writer()
        .try_init();
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "needs chromium, wasm-bindgen output, and scripts/journey.sh"]
async fn browser_and_native_trade_chunks() {
    init_log();
    let pkg = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("demo/pkg/mesh_transport.js");
    assert!(
        pkg.is_file(),
        "missing {}; run crates/mesh-transport/scripts/journey.sh",
        pkg.display()
    );
    let local = LocalSet::new();
    local
        .run_until(async {
            let dir = tempfile::tempdir().unwrap();
            let signing = test_key(5);
            let key = signing.verifying_key();
            Fixture::create(
                dir.path(),
                signing,
                16 * 1024,
                1000,
                live_entries(synthetic_records(1500)),
            )
            .unwrap();
            let state = AppState::from_config(&Config::new(dir.path(), key)).unwrap();
            let roots = roots_of(&state);
            assert!(roots.len() >= 3, "need three chunks, got {}", roots.len());
            let (a, b, c) = (roots[0], roots[1], roots[2]);
            let a_bytes = chunk_bytes(&state, &a);
            let b_bytes = chunk_bytes(&state, &b);
            let counts = Arc::new(Mutex::new(HashMap::<String, u64>::new()));
            let addr = serve_index(state, Arc::clone(&counts)).await;
            let server = format!("http://{addr}");
            let key_hex = mesh_transport::ids::encode(&key.to_bytes());
            let ends = Ends {
                a,
                b,
                c,
                a_bytes,
                b_bytes,
            };

            phase("answer", &server, &key_hex, key, &ends, &counts).await;
            counts.lock().unwrap().clear();
            phase("offer", &server, &key_hex, key, &ends, &counts).await;
        })
        .await;
}

struct Ends {
    a: ChunkId,
    b: ChunkId,
    c: ChunkId,
    a_bytes: Vec<u8>,
    b_bytes: Vec<u8>,
}

async fn phase(
    dial: &str,
    server: &str,
    key_hex: &str,
    key: VerifyingKey,
    ends: &Ends,
    counts: &Arc<Mutex<HashMap<String, u64>>>,
) {
    let a = &ends.a;
    let b = &ends.b;
    let c = &ends.c;
    let a_bytes = ends.a_bytes.clone();
    let b_bytes = ends.b_bytes.clone();
    let reports: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let demo = serve_demo(b_bytes, &b.to_hex(), Arc::clone(&reports)).await;
    let live = Arc::new(Mutex::new(Live::default()));
    let (stop, rx) = watch::channel(false);
    let peer = tokio::task::spawn_local(native::run(
        Opts {
            server: server.to_string(),
            key,
            offer: true,
            hold: Some(a_bytes),
            want_background: vec![*b],
            want_urgent: vec![*c],
            want_all_urgent: false,
            live: Some(Arc::clone(&live)),
        },
        rx,
    ));
    let page = format!(
        "http://{demo}/?server={server}&key={key_hex}&dial={dial}&holdUrl=http://{demo}/chunk/{}&wantBg={}&wantUrgent={}&report=http://{demo}/report&auto=1",
        b.to_hex(),
        a.to_hex(),
        c.to_hex(),
    );
    let mut chrome = spawn_chrome(&page);
    let deadline = Instant::now() + Duration::from_secs(45);
    let mut ok = false;
    let mut last_browser = String::new();
    let mut peer = Some(peer);
    let mut peer_end = String::new();
    while Instant::now() < deadline {
        if peer.as_ref().is_some_and(|p| p.is_finished()) {
            peer_end = format!("{:?}", peer.take().unwrap().await);
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        let native = live.lock().unwrap().clone();
        let browser = reports.lock().unwrap().last().cloned().unwrap_or_default();
        last_browser = browser.clone();
        let parsed: serde_json::Value =
            serde_json::from_str(&browser).unwrap_or(serde_json::json!({}));
        let up = parsed["chunks_up"].as_u64().unwrap_or(0);
        let down = parsed["chunks_down"].as_u64().unwrap_or(0);
        let held = parsed["held"].as_array().cloned().unwrap_or_default();
        let holds = |id: &ChunkId| held.iter().any(|v| v.as_str() == Some(&id.to_hex()));
        if native.chunks_up >= 1
            && native.chunks_down >= 1
            && up >= 1
            && down >= 1
            && native.held.contains(a)
            && native.held.contains(b)
            && native.held.contains(c)
            && holds(a)
            && holds(b)
            && holds(c)
        {
            ok = true;
            break;
        }
    }
    let native = live.lock().unwrap().clone();
    let hits = counts.lock().unwrap().clone();
    let _ = stop.send(true);
    let _ = chrome.kill();
    let _ = chrome.wait();
    if let Some(peer) = peer {
        let _ = tokio::time::timeout(Duration::from_secs(3), peer).await;
    }
    assert!(
        ok,
        "dial={dial} native={native:?} browser={last_browser} http={hits:?} peer={peer_end}"
    );
    assert_eq!(
        hits.get(&a.to_hex()).copied().unwrap_or(0),
        0,
        "A was seeded"
    );
    assert_eq!(
        hits.get(&b.to_hex()).copied().unwrap_or(0),
        0,
        "B was seeded"
    );
    assert!(
        hits.get(&c.to_hex()).copied().unwrap_or(0) >= 1,
        "C should come from the seed: {hits:?}"
    );
}

fn spawn_chrome(url: &str) -> Child {
    let profile = tempfile::tempdir().unwrap();
    let profile_path = profile.keep();
    Command::new("/usr/bin/chromium")
        .arg("--headless=new")
        .arg("--no-sandbox")
        .arg("--disable-gpu")
        .arg("--disable-features=WebRtcHideLocalIpsWithMdns")
        .arg("--disable-background-timer-throttling")
        .arg("--disable-renderer-backgrounding")
        .arg("--allow-loopback-in-peer-connection")
        .arg(format!("--user-data-dir={}", profile_path.display()))
        .arg(url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("chromium")
}

async fn serve_index(state: AppState, counts: Arc<Mutex<HashMap<String, u64>>>) -> SocketAddr {
    let app = index_server::router(state).layer(axum::middleware::from_fn(
        move |req: Request, next: Next| {
            let counts = Arc::clone(&counts);
            async move {
                let path = req.uri().path().to_string();
                let res = next.run(req).await;
                if res.status().is_success() {
                    if let Some(root) = path.strip_prefix("/chunks/") {
                        *counts.lock().unwrap().entry(root.to_string()).or_default() += 1;
                    }
                }
                res
            }
        },
    ));
    bind(app).await
}

#[derive(Clone)]
struct Demo {
    chunk: Arc<Vec<u8>>,
    hex: String,
    reports: Arc<Mutex<Vec<String>>>,
    dir: PathBuf,
}

async fn serve_demo(chunk: Vec<u8>, hex: &str, reports: Arc<Mutex<Vec<String>>>) -> SocketAddr {
    let demo = Demo {
        chunk: Arc::new(chunk),
        hex: hex.to_string(),
        reports,
        dir: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("demo"),
    };
    let app = Router::new()
        .route("/chunk/{hex}", get(held_chunk))
        .route("/report", post(report))
        .fallback(get(static_file))
        .with_state(demo);
    bind(app).await
}

async fn held_chunk(State(demo): State<Demo>, Path(hex): Path<String>) -> Response {
    if hex == demo.hex {
        (
            [(header::CONTENT_TYPE, "application/octet-stream")],
            demo.chunk.as_slice().to_vec(),
        )
            .into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

async fn report(State(demo): State<Demo>, body: String) -> StatusCode {
    demo.reports.lock().unwrap().push(body);
    StatusCode::NO_CONTENT
}

async fn static_file(State(demo): State<Demo>, req: Request) -> Response {
    let path = req.uri().path();
    let rel = if path == "/" {
        "index.html".to_string()
    } else {
        path.trim_start_matches('/').to_string()
    };
    if rel.contains("..") {
        return StatusCode::NOT_FOUND.into_response();
    }
    let file = demo.dir.join(&rel);
    let Ok(body) = std::fs::read(&file) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let ctype = if rel.ends_with(".wasm") {
        "application/wasm"
    } else if rel.ends_with(".js") {
        "text/javascript"
    } else {
        "text/html"
    };
    ([(header::CONTENT_TYPE, ctype)], body).into_response()
}

fn roots_of(state: &AppState) -> Vec<ChunkId> {
    let mut roots = Vec::new();
    for c in state.current().manifest().chunk_refs() {
        if !roots.contains(&c.root) {
            roots.push(c.root);
        }
    }
    roots
}

fn chunk_bytes(state: &AppState, id: &ChunkId) -> Vec<u8> {
    state
        .current()
        .chunk(id)
        .expect("chunk")
        .verified_bytes()
        .expect("verify")
        .to_vec()
}

async fn bind(app: Router) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });
    addr
}
