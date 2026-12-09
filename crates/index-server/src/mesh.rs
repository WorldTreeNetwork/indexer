//! Mesh signalling on `GET /mesh/v1`.
//!
//! The hub is sans-IO. This module draws the connection id, resolves the
//! observed source with the tracker trusted-proxy rule, and moves bytes.
//! The lock is not held across `.await`. SDP, ICE candidates, and socket
//! addresses are not logged.

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, State};
use axum::http::HeaderMap;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use mesh_transport::ids::{self, ConnId};
use mesh_transport::{Hub, HubConfig, Output};
use tokio::sync::{mpsc, watch};

use crate::config::Config;
use crate::state::AppState;

const FRAME: usize = 65536;

/// Operator settings. Defaults match the spec: on, no STUN, 32 per address.
#[derive(Clone, Debug)]
pub struct MeshSignalConfig {
    pub enabled: bool,
    pub stun: Vec<String>,
    pub per_ip: usize,
}

impl Default for MeshSignalConfig {
    fn default() -> Self {
        MeshSignalConfig {
            enabled: true,
            stun: Vec::new(),
            per_ip: 32,
        }
    }
}

/// CLI flags flattened into [`crate::cli::ServeArgs`].
#[derive(clap::Args, Debug, Clone)]
pub struct MeshSignalArgs {
    /// Do not serve `GET /mesh/v1`.
    #[arg(long = "mesh-disable", default_value_t = false)]
    pub mesh_disable: bool,
    /// STUN server advertised in the welcome (`stun:host:port`). Repeatable.
    /// Empty by default: nothing here is a hard-coded public server.
    #[arg(long = "mesh-stun")]
    pub mesh_stun: Vec<String>,
    /// Connections allowed from one observed TCP address.
    #[arg(long = "mesh-per-ip", default_value_t = 32)]
    pub mesh_per_ip: usize,
}

impl MeshSignalArgs {
    pub fn to_config(&self) -> MeshSignalConfig {
        MeshSignalConfig {
            enabled: !self.mesh_disable,
            stun: self.mesh_stun.clone(),
            per_ip: self.mesh_per_ip,
        }
    }
}

enum Cmd {
    Send(String),
    Close,
}

struct Core {
    hub: Hub,
    tx: HashMap<ConnId, mpsc::UnboundedSender<Cmd>>,
    manifests: VecDeque<[u8; 32]>,
}

struct Shared {
    started: Instant,
    core: Mutex<Core>,
}

/// In-process signalling runtime. Clone is cheap; the hub is behind one mutex.
#[derive(Clone)]
pub struct Runtime {
    enabled: bool,
    shared: Arc<Shared>,
}

impl Runtime {
    pub fn new(cfg: MeshSignalConfig) -> Self {
        Runtime {
            enabled: cfg.enabled,
            shared: Arc::new(Shared {
                started: Instant::now(),
                core: Mutex::new(Core {
                    hub: Hub::new(HubConfig::production(cfg.stun, cfg.per_ip)),
                    tx: HashMap::new(),
                    manifests: VecDeque::new(),
                }),
            }),
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Remember an adopted manifest. The last eight stay joinable. Members of
    /// an older id are not removed.
    pub fn note_manifest(&self, id: [u8; 32]) {
        if !self.enabled {
            return;
        }
        let mut g = self.lock();
        if g.manifests.contains(&id) {
            return;
        }
        g.manifests.push_back(id);
        while g.manifests.len() > 8 {
            g.manifests.pop_front();
        }
        let ids: Vec<[u8; 32]> = g.manifests.iter().copied().collect();
        g.hub.set_manifests(ids);
    }

    /// Idle and signalling-session expiry. Sync; the caller awaits outside.
    pub fn tick(&self) {
        if !self.enabled {
            return;
        }
        let now = self.now();
        let mut g = self.lock();
        g.hub.handle_timeout(now);
        self.dispatch(&mut g);
    }

    fn now(&self) -> u64 {
        self.shared.started.elapsed().as_millis() as u64
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Core> {
        self.shared.core.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn dispatch(&self, g: &mut Core) {
        let mut outs = Vec::new();
        while let Some(o) = g.hub.poll_output() {
            outs.push(o);
        }
        for o in outs {
            match o {
                Output::Send { conn, text } => {
                    if let Some(tx) = g.tx.get(&conn) {
                        let _ = tx.send(Cmd::Send(text));
                    }
                }
                Output::Close { conn } => {
                    if let Some(tx) = g.tx.remove(&conn) {
                        let _ = tx.send(Cmd::Close);
                    }
                }
            }
        }
    }

    async fn serve(self, mut socket: WebSocket, ip: IpAddr) {
        let id = ConnId(ids::random_bytes());
        let (tx, mut rx) = mpsc::unbounded_channel();
        let accepted = {
            let mut g = self.lock();
            let now = self.now();
            if g.hub.connect(id, ip, now).is_err() {
                false
            } else {
                g.tx.insert(id, tx);
                self.dispatch(&mut g);
                let stats = g.hub.stats();
                tracing::info!(
                    %id,
                    connections = stats.connections,
                    swarms = stats.swarms,
                    sessions = stats.sessions,
                    "mesh connect"
                );
                true
            }
        };
        if !accepted {
            tracing::info!("mesh full");
            let _ = socket.send(Message::Close(None)).await;
            return;
        }
        loop {
            tokio::select! {
                cmd = rx.recv() => {
                    match cmd {
                        Some(Cmd::Send(text)) => {
                            let n = text.len();
                            if socket.send(Message::Text(text.into())).await.is_err() {
                                self.finish(id, false);
                                return;
                            }
                            self.drained(id, n);
                        }
                        Some(Cmd::Close) | None => {
                            self.finish(id, false);
                            let _ = socket.send(Message::Close(None)).await;
                            return;
                        }
                    }
                }
                msg = socket.recv() => {
                    match msg {
                        Some(Ok(Message::Text(t))) => {
                            if t.len() > FRAME {
                                self.finish(id, true);
                                return;
                            }
                            tracing::debug!(%id, t = msg_type(&t), "mesh");
                            self.handle_text(id, &t);
                        }
                        Some(Ok(Message::Binary(_))) => {
                            self.finish(id, true);
                            return;
                        }
                        Some(Ok(Message::Ping(_))) | Some(Ok(Message::Pong(_))) => {}
                        Some(Ok(Message::Close(_))) | None => {
                            self.finish(id, false);
                            return;
                        }
                        Some(Err(_)) => {
                            self.finish(id, true);
                            return;
                        }
                    }
                }
            }
        }
    }

    fn handle_text(&self, id: ConnId, text: &str) {
        let mut g = self.lock();
        g.hub.handle_text(id, text, self.now());
        self.dispatch(&mut g);
    }

    fn drained(&self, id: ConnId, n: usize) {
        let mut g = self.lock();
        g.hub.drained(id, n);
        self.dispatch(&mut g);
    }

    fn finish(&self, id: ConnId, invalid: bool) {
        let mut g = self.lock();
        g.tx.remove(&id);
        let now = self.now();
        if invalid {
            g.hub.handle_invalid(id, now);
        } else {
            g.hub.disconnect(id, now);
        }
        self.dispatch(&mut g);
        let stats = g.hub.stats();
        drop(g);
        tracing::info!(
            %id,
            connections = stats.connections,
            swarms = stats.swarms,
            sessions = stats.sessions,
            "mesh disconnect"
        );
    }
}

fn msg_type(text: &str) -> String {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|v| v.get("t").and_then(|t| t.as_str()).map(str::to_string))
        .unwrap_or_else(|| "?".into())
}

/// Empty when signalling is disabled, so the path is a 404.
pub fn routes(enabled: bool) -> Router<AppState> {
    if !enabled {
        return Router::new();
    }
    Router::new().route("/mesh/v1", get(upgrade))
}

async fn upgrade(
    ws: WebSocketUpgrade,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<crate::client_addr::ObservedPeer>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    let mesh = state.mesh().clone();
    let forwarded = crate::client_addr::join_forwarded(
        headers
            .get_all("x-forwarded-for")
            .iter()
            .map(|value| value.to_str().ok()),
    );
    let ip = crate::client_addr::observed_client(
        &peer,
        forwarded.as_deref(),
        &state.tracker().cfg.trusted_proxies,
        state.forwarded_for_scope(),
    );
    ws.max_message_size(FRAME)
        .max_frame_size(FRAME)
        .on_upgrade(move |socket| mesh.serve(socket, ip))
}

/// 250 ms timer. Idle is 60 s and a signalling session lives 30 s.
pub fn spawn(
    cfg: &Config,
    state: AppState,
    mut stop: watch::Receiver<bool>,
    tasks: &mut tokio::task::JoinSet<anyhow::Result<()>>,
) {
    if !cfg.mesh.enabled {
        return;
    }
    tracing::info!(
        per_ip = cfg.mesh.per_ip,
        stun = cfg.mesh.stun.len(),
        "mesh signalling on /mesh/v1"
    );
    tasks.spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(250));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                r = stop.wait_for(|s| *s) => {
                    r.ok();
                    return Ok(());
                }
                _ = tick.tick() => state.mesh().tick(),
            }
        }
    });
}
