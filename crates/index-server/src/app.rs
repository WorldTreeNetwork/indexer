//! Router assembly and server lifecycle.

use std::net::SocketAddr;
use std::time::Duration;

use anyhow::{Context, Result};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{header, HeaderName, Method};
use axum::middleware::{from_fn_with_state, Next};
use axum::response::Response;
use axum::Router;
use tokio::sync::watch;
use tokio::task::JoinSet;
use tower_http::cors::{Any, CorsLayer};

use crate::client_addr::ForwardedForScope;
use crate::config::Config;
use crate::state::{AppState, ReloadOutcome};

/// Every HTTP route of the binary. A protocol lane adds one `.merge` line.
pub fn router(state: AppState) -> Router {
    // Mesh is merged after CORS so the layer does not cover `/mesh/v1` and
    // the allow-list stays GET/HEAD/OPTIONS. The latch is outside that merge:
    // a layer above `merge(mesh)` would miss `/mesh/v1`.
    let mesh = crate::mesh::routes(state.mesh().enabled());
    let latch = state.clone();
    Router::new()
        .merge(crate::http::routes())
        .merge(crate::torznab::routes())
        .merge(crate::search::routes())
        .merge(crate::tracker::routes())
        .merge(crate::index_torrent::routes())
        .layer(cors())
        .merge(mesh)
        .layer(from_fn_with_state(latch, latch_forwarded))
        .with_state(state)
}

/// `connection` stores the walk of the first request hyper parsed, including
/// a 404. `request` leaves the cell empty and each handler walks its own header.
async fn latch_forwarded(
    State(st): State<AppState>,
    ConnectInfo(peer): ConnectInfo<crate::client_addr::ObservedPeer>,
    req: Request,
    next: Next,
) -> Response {
    if st.forwarded_for_scope() == ForwardedForScope::Connection {
        let forwarded = crate::client_addr::join_forwarded(
            req.headers()
                .get_all("x-forwarded-for")
                .iter()
                .map(|value| value.to_str().ok()),
        );
        let _ = crate::client_addr::observed_client(
            &peer,
            forwarded.as_deref(),
            &st.tracker().cfg.trusted_proxies,
            ForwardedForScope::Connection,
        );
    }
    next.run(req).await
}

/// Public, read-only API: any origin may GET/HEAD with Range.
pub fn cors() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::GET, Method::HEAD, Method::OPTIONS])
        .allow_headers([header::RANGE, header::IF_NONE_MATCH, header::IF_RANGE])
        .expose_headers([
            header::CONTENT_LENGTH,
            header::CONTENT_RANGE,
            header::ACCEPT_RANGES,
            header::ETAG,
            HeaderName::from_static(crate::http::SEQUENCE_HEADER),
        ])
        .max_age(Duration::from_secs(86400))
}

/// Tasks of a running server; each returns when shutdown is signalled.
pub type Tasks = JoinSet<Result<()>>;

/// A started server. Dropping it does not stop it; call [`shutdown`](Self::shutdown).
pub struct RunningServer {
    http_addr: SocketAddr,
    state: AppState,
    shutdown: watch::Sender<bool>,
    tasks: Tasks,
}

impl RunningServer {
    /// The bound HTTP address (resolves port 0).
    pub fn http_addr(&self) -> SocketAddr {
        self.http_addr
    }

    pub fn state(&self) -> &AppState {
        &self.state
    }

    /// Signal every task to stop and wait for them.
    pub async fn shutdown(mut self) -> Result<()> {
        let _ = self.shutdown.send(true);
        while let Some(r) = self.tasks.join_next().await {
            r??;
        }
        Ok(())
    }

    /// Run until Ctrl-C / SIGTERM or until a task fails, then shut down.
    pub async fn run_until_signal(mut self) -> Result<()> {
        tokio::select! {
            _ = terminate() => {}
            Some(r) = self.tasks.join_next() => { r??; }
        }
        self.shutdown().await
    }
}

async fn terminate() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut term = signal(SignalKind::terminate()).expect("SIGTERM handler");
        tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = term.recv() => {} }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}

/// Open the data directory, bind every listener, spawn every task.
pub async fn start(cfg: Config) -> Result<RunningServer> {
    let c = cfg.clone();
    let state = tokio::task::spawn_blocking(move || AppState::from_config(&c))
        .await
        .context("open task")??;
    let (tx, rx) = watch::channel(false);
    let mut tasks = Tasks::new();

    let listener = tokio::net::TcpListener::bind(cfg.http_addr)
        .await
        .with_context(|| format!("binding HTTP on {}", cfg.http_addr))?;
    let http_addr = listener.local_addr()?;
    tracing::info!(%http_addr, "HTTP listening");
    if cfg.proxy_protocol && cfg.tracker.trusted_proxies.is_empty() {
        tracing::warn!(
            "--proxy-protocol is on and no --trusted-proxy is set; serving every connection as today"
        );
    }
    if cfg.forwarded_for_scope == ForwardedForScope::Connection
        && cfg.tracker.trusted_proxies.is_empty()
    {
        tracing::warn!(
            "--forwarded-for-scope connection is set and no --trusted-proxy is set; serving every connection as today"
        );
    }
    let app = router(state.clone());
    let mut stop = rx.clone();
    if cfg.proxy_protocol {
        let trusted = cfg.tracker.trusted_proxies.clone();
        tasks.spawn(async move {
            crate::proxy_listen::serve_proxied(listener, app, trusted, stop).await
        });
    } else {
        let check_first_head = cfg.forwarded_for_scope == ForwardedForScope::Connection
            && !cfg.tracker.trusted_proxies.is_empty();
        let listener = crate::proxy_listen::DirectListener::new(
            listener,
            cfg.tracker.trusted_proxies.clone(),
            check_first_head,
        );
        tasks.spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<crate::client_addr::ObservedPeer>(),
            )
            .with_graceful_shutdown(async move {
                let _ = stop.wait_for(|flag| *flag).await;
            })
            .await?;
            Ok(())
        });
    }

    spawn_reloader(&cfg, state.clone(), rx.clone(), &mut tasks);
    crate::tracker::spawn(&cfg, state.clone(), rx.clone(), &mut tasks).await?;
    crate::index_torrent::spawn(&cfg, state.clone(), http_addr, rx.clone(), &mut tasks);
    crate::mesh::spawn(&cfg, state.clone(), rx.clone(), &mut tasks);
    crate::ranked::spawn(state.clone(), rx.clone(), &mut tasks);
    crate::library::spawn(state.clone(), rx.clone(), &mut tasks);

    Ok(RunningServer {
        http_addr,
        state,
        shutdown: tx,
        tasks,
    })
}

fn log_outcome(o: ReloadOutcome) {
    if let ReloadOutcome::Adopted { sequence } = o {
        tracing::info!(sequence, "reload adopted");
    }
}

/// Interval and SIGHUP reloads.
fn spawn_reloader(
    cfg: &Config,
    state: AppState,
    mut stop: watch::Receiver<bool>,
    tasks: &mut Tasks,
) {
    let interval = cfg.reload_interval;
    let sighup = cfg.reload_on_sighup;
    tasks.spawn(async move {
        #[cfg(unix)]
        let mut hup = if sighup {
            Some(tokio::signal::unix::signal(
                tokio::signal::unix::SignalKind::hangup(),
            )?)
        } else {
            None
        };
        #[cfg(not(unix))]
        let _ = sighup;
        let mut tick = interval.map(|d| {
            let mut t = tokio::time::interval(d);
            t.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            t
        });
        loop {
            let on_tick = async {
                match tick.as_mut() {
                    Some(t) => {
                        t.tick().await;
                    }
                    None => std::future::pending::<()>().await,
                }
            };
            #[cfg(unix)]
            let on_hup = async {
                match hup.as_mut() {
                    Some(h) => {
                        h.recv().await;
                    }
                    None => std::future::pending::<()>().await,
                }
            };
            #[cfg(not(unix))]
            let on_hup = std::future::pending::<()>();
            tokio::select! {
                _ = stop.changed() => return Ok(()),
                _ = on_tick => log_outcome(state.reload().await),
                _ = on_hup => log_outcome(state.reload().await),
            }
        }
    });
}
