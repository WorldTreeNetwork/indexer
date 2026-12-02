#![cfg(feature = "native-peer")]
//! Two native peers trade one chunk over QUIC. The HTTP chunk route stays idle.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::Request;
use axum::middleware::Next;
use index_format::{ChunkId, Entry, VerifyingKey};
use index_server::testing::{synthetic_records, test_key, Fixture};
use index_server::{AppState, Config};
use mesh_transport::native::{self, Live, Opts};
use tokio::sync::watch;
use tokio::task::LocalSet;

fn live_entries(records: Vec<index_format::Record>) -> Vec<Entry> {
    records.into_iter().map(Entry::Live).collect()
}

#[tokio::test(flavor = "current_thread")]
async fn two_native_peers_trade_a_chunk_over_quic() {
    let local = LocalSet::new();
    local
        .run_until(async {
            let dir = tempfile::tempdir().unwrap();
            let signing = test_key(4);
            let key = signing.verifying_key();
            Fixture::create(
                dir.path(),
                signing,
                16 * 1024,
                1000,
                live_entries(synthetic_records(800)),
            )
            .unwrap();
            let state = AppState::from_config(&Config::new(dir.path(), key)).unwrap();
            let roots = roots_of(&state);
            assert!(roots.len() >= 2, "need two chunks, got {}", roots.len());
            let (a, b) = (roots[0], roots[1]);
            let a_bytes = chunk_bytes(&state, &a);
            let b_bytes = chunk_bytes(&state, &b);
            let counts = Arc::new(Mutex::new(HashMap::<String, u64>::new()));
            let addr = serve(state, Arc::clone(&counts)).await;
            let server = format!("http://{addr}");

            let live_a = Arc::new(Mutex::new(Live::default()));
            let live_b = Arc::new(Mutex::new(Live::default()));
            let (stop_a, rx_a) = watch::channel(false);
            let (stop_b, rx_b) = watch::channel(false);
            let peer_a = tokio::task::spawn_local(native::run(
                opts(server.clone(), key, a_bytes, b, Arc::clone(&live_a)),
                rx_a,
            ));
            let peer_b = tokio::task::spawn_local(native::run(
                opts(server, key, b_bytes, a, Arc::clone(&live_b)),
                rx_b,
            ));

            let deadline = Instant::now() + Duration::from_secs(25);
            let mut traded = false;
            while Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let ga = live_a.lock().unwrap().clone();
                let gb = live_b.lock().unwrap().clone();
                if ga.chunks_up >= 1
                    && ga.chunks_down >= 1
                    && gb.chunks_up >= 1
                    && gb.chunks_down >= 1
                    && ga.held.contains(&a)
                    && ga.held.contains(&b)
                    && gb.held.contains(&a)
                    && gb.held.contains(&b)
                {
                    traded = true;
                    break;
                }
            }
            let snap_a = live_a.lock().unwrap().clone();
            let snap_b = live_b.lock().unwrap().clone();
            let hits = counts.lock().unwrap().clone();
            let _ = stop_a.send(true);
            let _ = stop_b.send(true);
            let _ = tokio::time::timeout(Duration::from_secs(3), peer_a).await;
            let _ = tokio::time::timeout(Duration::from_secs(3), peer_b).await;
            assert!(
                traded,
                "quic trade did not finish: a={snap_a:?} b={snap_b:?} http={hits:?}"
            );
            assert!(hits.is_empty(), "chunk route was used: {hits:?}");
        })
        .await;
}

fn opts(
    server: String,
    key: VerifyingKey,
    hold: Vec<u8>,
    want: ChunkId,
    live: Arc<Mutex<Live>>,
) -> Opts {
    Opts {
        server,
        key,
        offer: true,
        hold: Some(hold),
        want_background: vec![want],
        want_urgent: Vec::new(),
        want_all_urgent: false,
        live: Some(live),
    }
}

async fn serve(state: AppState, counts: Arc<Mutex<HashMap<String, u64>>>) -> SocketAddr {
    let app = index_server::router(state).layer(axum::middleware::from_fn(
        move |req: Request, next: Next| {
            let counts = Arc::clone(&counts);
            async move {
                let path = req.uri().path().to_string();
                let res = next.run(req).await;
                if res.status().is_success() {
                    if let Some(root) = path.strip_prefix("/chunks/") {
                        *counts
                            .lock()
                            .unwrap()
                            .entry(root.to_string())
                            .or_default() += 1;
                    }
                }
                res
            }
        },
    ));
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
