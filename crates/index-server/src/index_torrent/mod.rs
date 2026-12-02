//! The adopted index as one BitTorrent v1 torrent, with this process as a
//! BEP 19 webseed. Contract: `openspec/changes/add-serve-index-torrent/`.

mod encode;

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::{Mutex, MutexGuard};

use arc_swap::ArcSwapOption;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use bytes::Bytes;
use index_format::{ManifestId, MANIFEST_PATH};
use tokio::sync::{watch, Notify};
use tokio::task::JoinSet;

use crate::config::Config;
use crate::http::{bytes_response, load_verified, not_modified, IMMUTABLE, SEQUENCE_HEADER};
use crate::state::{hex, AppState, Snapshot};
use crate::tracker::ExtraCapFull;

use encode::{encode, EncodeIn};

/// Settings. `enabled` defaults to true and has no CLI switch.
#[derive(Clone, Debug)]
pub struct IndexTorrentConfig {
    pub enabled: bool,
    /// Raw `--index-webseed-url`. Checked when the task starts.
    pub webseed_url: Option<String>,
    pub webseed_from_bind: bool,
}

impl Default for IndexTorrentConfig {
    fn default() -> Self {
        IndexTorrentConfig {
            enabled: true,
            webseed_url: None,
            webseed_from_bind: false,
        }
    }
}

/// CLI flags flattened into [`crate::cli::ServeArgs`].
#[derive(clap::Args, Debug, Clone)]
pub struct IndexTorrentArgs {
    /// Public base of `/webseed/` (`http://` or `https://`). A missing trailing slash is appended.
    #[arg(long = "index-webseed-url")]
    pub webseed_url: Option<String>,
    /// When `--index-webseed-url` is absent, use `http://{bound address}/webseed/` if that address is a specific IP.
    #[arg(long = "index-webseed-from-bind", default_value_t = false)]
    pub webseed_from_bind: bool,
}

impl IndexTorrentArgs {
    pub fn to_config(&self) -> IndexTorrentConfig {
        IndexTorrentConfig {
            enabled: true,
            webseed_url: self.webseed_url.clone(),
            webseed_from_bind: self.webseed_from_bind,
        }
    }
}

struct Published {
    metainfo: Bytes,
    infohash: [u8; 20],
    name: String,
    manifest_id_hex: String,
    sequence: u64,
    snapshot: Arc<Snapshot>,
    magnet: Bytes,
}

/// Build state shared with [`AppState`]. HTTP handlers only clone an `Arc`.
pub struct Runtime {
    enabled: bool,
    published: ArcSwapOption<Published>,
    registered: Mutex<Option<[u8; 20]>>,
    /// Held across the snapshot store and across the publish swap, so a
    /// build of snapshot A cannot be stored after a newer snapshot is adopted.
    gate: Mutex<()>,
    notify: Notify,
    webseed: Mutex<Option<String>>,
}

impl Runtime {
    pub fn new(cfg: IndexTorrentConfig) -> Self {
        Runtime {
            enabled: cfg.enabled,
            published: ArcSwapOption::from(None),
            registered: Mutex::new(None),
            gate: Mutex::new(()),
            notify: Notify::new(),
            webseed: Mutex::new(None),
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// `Notify::notify_one`: one permit survives a poke during a build.
    pub fn poke(&self) {
        self.notify.notify_one();
    }

    pub(crate) fn publish_gate(&self) -> MutexGuard<'_, ()> {
        self.gate.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn set_webseed(&self, url: Option<String>) {
        *self.webseed.lock().unwrap_or_else(|e| e.into_inner()) = url;
    }

    fn webseed(&self) -> Option<String> {
        self.webseed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn published(&self) -> Option<Arc<Published>> {
        self.published.load_full()
    }

    fn published_manifest_id(&self) -> Option<ManifestId> {
        self.published().map(|p| *p.snapshot.id())
    }

    fn notified(&self) -> tokio::sync::futures::Notified<'_> {
        self.notify.notified()
    }

    fn registered_lock(&self) -> MutexGuard<'_, Option<[u8; 20]>> {
        self.registered.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn store(&self, published: Arc<Published>) {
        self.published.store(Some(published));
    }
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/index.torrent", get(torrent))
        .route("/index.magnet", get(magnet))
        .route("/webseed/{name}/{*path}", get(webseed))
}

/// One build at a time, after the HTTP listener is bound. No task when disabled.
pub fn spawn(
    cfg: &Config,
    state: AppState,
    bound: SocketAddr,
    stop: watch::Receiver<bool>,
    tasks: &mut JoinSet<anyhow::Result<()>>,
) {
    if !cfg.index_torrent.enabled {
        return;
    }
    let webseed = resolve_webseed(&cfg.index_torrent, bound);
    if let Some(url) = &webseed {
        tracing::info!(%url, "index torrent webseed");
    }
    state.index_torrent().set_webseed(webseed);
    tasks.spawn(async move { run(state, stop).await });
}

async fn run(state: AppState, mut stop: watch::Receiver<bool>) -> anyhow::Result<()> {
    loop {
        if *stop.borrow() {
            return Ok(());
        }
        let snap = state.current();
        let id = *snap.id();
        if state.index_torrent().published_manifest_id() != Some(id) {
            match build_off_thread(&state, snap).await {
                Ok(published) => publish_if_current(&state, published),
                Err(e) => tracing::error!(error = %e, "index torrent build failed"),
            }
            if *stop.borrow() {
                return Ok(());
            }
            if *state.current().id() != id {
                continue;
            }
        }
        let notified = state.index_torrent().notified();
        tokio::pin!(notified);
        tokio::select! {
            biased;
            res = stop.changed() => {
                let _ = res;
                return Ok(());
            }
            _ = &mut notified => {}
        }
    }
}

async fn build_off_thread(state: &AppState, snap: Arc<Snapshot>) -> Result<Published, String> {
    let state = state.clone();
    match tokio::task::spawn_blocking(move || build(&state, &snap)).await {
        Ok(r) => r,
        Err(_) => Err("index torrent build task failed".into()),
    }
}

fn build(state: &AppState, snap: &Arc<Snapshot>) -> Result<Published, String> {
    let files = index_format::torrent_layout(snap.manifest());
    let piece_length = u64::from(snap.manifest().chunk_size);
    let name = format!("index-{}", snap.id_hex());
    let announce = state.tracker().cfg.announce_urls.clone();
    let webseed = state.index_torrent().webseed();
    let encoded = encode(&EncodeIn {
        files: &files,
        manifest: snap.signed(),
        piece_length,
        name: &name,
        announce: &announce,
        webseed: webseed.as_deref(),
    })?;
    Ok(Published {
        metainfo: encoded.metainfo,
        infohash: encoded.infohash,
        name,
        manifest_id_hex: snap.id_hex(),
        sequence: snap.sequence(),
        snapshot: Arc::clone(snap),
        magnet: Bytes::from(encoded.magnet),
    })
}

/// Unregister, register, store. No build work. The caller already finished the encode.
fn publish_if_current(state: &AppState, new: Published) {
    let rt = state.index_torrent();
    let _gate = rt.publish_gate();
    if *state.current().id() != *new.snapshot.id() {
        return;
    }
    let mut registered = rt.registered_lock();
    if let Some(prev) = *registered {
        if prev != new.infohash {
            state.unregister_tracked_infohash(&prev);
            *registered = None;
        }
    }
    match state.register_tracked_infohash(new.infohash) {
        Ok(()) => *registered = Some(new.infohash),
        Err(ExtraCapFull) => {
            tracing::warn!(
                infohash = %hex(&new.infohash),
                "index torrent was not registered; the extra set is full"
            );
        }
    }
    rt.store(Arc::new(new));
}

fn resolve_webseed(cfg: &IndexTorrentConfig, bound: SocketAddr) -> Option<String> {
    if let Some(raw) = &cfg.webseed_url {
        if let Some(url) = normalize_explicit(raw) {
            return Some(url);
        }
        tracing::warn!(
            url = %raw,
            "index webseed URL is not http or https; this torrent has no webseed"
        );
        return None;
    }
    if cfg.webseed_from_bind {
        if bound.ip().is_unspecified() {
            tracing::warn!(
                %bound,
                "index webseed bind address is unspecified; this torrent has no webseed"
            );
            return None;
        }
        return Some(format!("http://{bound}/webseed/"));
    }
    tracing::warn!("this torrent has no webseed");
    None
}

/// `http://` or `https://`, with one trailing slash. Anything else is rejected.
/// The rest of the operator's URL is not rewritten.
fn normalize_explicit(raw: &str) -> Option<String> {
    if !(raw.starts_with("http://") || raw.starts_with("https://")) {
        return None;
    }
    if raw.ends_with('/') {
        Some(raw.to_string())
    } else {
        Some(format!("{raw}/"))
    }
}

fn json_error(status: StatusCode, msg: &str) -> Response {
    #[derive(serde::Serialize)]
    struct E<'a> {
        error: &'a str,
    }
    (status, Json(E { error: msg })).into_response()
}

fn unavailable() -> Response {
    Response::builder()
        .status(StatusCode::SERVICE_UNAVAILABLE)
        .header(header::RETRY_AFTER, "1")
        .body(Body::empty())
        .expect("503")
}

fn require_enabled(st: &AppState) -> Result<(), Response> {
    if st.index_torrent().enabled() {
        Ok(())
    } else {
        Err(json_error(
            StatusCode::NOT_FOUND,
            "index torrent is disabled",
        ))
    }
}

fn with_sequence(mut resp: Response, seq: u64) -> Response {
    resp.headers_mut().insert(
        HeaderName::from_static(SEQUENCE_HEADER),
        HeaderValue::from(seq),
    );
    resp
}

fn document(body: Bytes, content_type: &'static str, etag: &str, seq: u64) -> Response {
    (
        StatusCode::OK,
        [
            (header::ETAG, HeaderValue::from_str(etag).expect("etag")),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-cache")),
            (header::CONTENT_TYPE, HeaderValue::from_static(content_type)),
            (header::CONTENT_LENGTH, HeaderValue::from(body.len())),
            (
                HeaderName::from_static(SEQUENCE_HEADER),
                HeaderValue::from(seq),
            ),
        ],
        Body::from(body),
    )
        .into_response()
}

async fn torrent(State(st): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(resp) = require_enabled(&st) {
        return resp;
    }
    let Some(p) = st.index_torrent().published() else {
        return unavailable();
    };
    let etag = format!("\"{}\"", p.manifest_id_hex);
    if let Some(resp) = not_modified(&headers, &etag, "no-cache") {
        return with_sequence(resp, p.sequence);
    }
    document(
        p.metainfo.clone(),
        "application/x-bittorrent",
        &etag,
        p.sequence,
    )
}

async fn magnet(State(st): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(resp) = require_enabled(&st) {
        return resp;
    }
    let Some(p) = st.index_torrent().published() else {
        return unavailable();
    };
    let etag = format!("\"{}\"", p.manifest_id_hex);
    if let Some(resp) = not_modified(&headers, &etag, "no-cache") {
        return with_sequence(resp, p.sequence);
    }
    document(
        p.magnet.clone(),
        "text/plain; charset=utf-8",
        &etag,
        p.sequence,
    )
}

async fn webseed(
    State(st): State<AppState>,
    Path((name, path)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = require_enabled(&st) {
        return resp;
    }
    let Some(p) = st.index_torrent().published() else {
        return json_error(StatusCode::NOT_FOUND, "not in the current index torrent");
    };
    if name != p.name {
        return json_error(StatusCode::NOT_FOUND, "not in the current index torrent");
    }
    // `{*path}` has no leading slash. Axum decodes `%7E` to `~`.
    if path == MANIFEST_PATH {
        let etag = format!("\"{}\"", p.manifest_id_hex);
        if let Some(resp) = not_modified(&headers, &etag, IMMUTABLE) {
            return resp;
        }
        return bytes_response(p.snapshot.signed().clone(), &etag, IMMUTABLE, &headers);
    }
    if let Some((seq, index)) = parse_chunk_path(&path) {
        let Some(h) = p.snapshot.chunk_at(seq, index) else {
            return json_error(StatusCode::NOT_FOUND, "not in the current index torrent");
        };
        let etag = format!("\"{}\"", h.root().to_hex());
        if let Some(resp) = not_modified(&headers, &etag, IMMUTABLE) {
            return resp;
        }
        let body = match load_verified(h).await {
            Ok(b) => b,
            Err(resp) => return resp,
        };
        return bytes_response(body, &etag, IMMUTABLE, &headers);
    }
    json_error(StatusCode::NOT_FOUND, "not in the current index torrent")
}

/// `s` + 20 digits + `/` + `c` + 10 digits. Overflow is `None` (404).
fn parse_chunk_path(path: &str) -> Option<(u64, usize)> {
    let b = path.as_bytes();
    if b.len() != 33 || b[0] != b's' || b[21] != b'/' || b[22] != b'c' {
        return None;
    }
    if !b[1..21].iter().all(u8::is_ascii_digit) || !b[23..33].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let seq = path[1..21].parse::<u64>().ok()?;
    let index = path[23..33].parse::<u64>().ok()?;
    usize::try_from(index).ok().map(|index| (seq, index))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(url: Option<&str>, from_bind: bool) -> IndexTorrentConfig {
        IndexTorrentConfig {
            enabled: true,
            webseed_url: url.map(str::to_string),
            webseed_from_bind: from_bind,
        }
    }

    #[test]
    fn explicit_url_wins_and_invalid_does_not_fall_through() {
        let bound: SocketAddr = "127.0.0.1:9".parse().unwrap();
        assert_eq!(
            resolve_webseed(&cfg(Some("https://index.example/webseed"), true), bound).as_deref(),
            Some("https://index.example/webseed/")
        );
        assert_eq!(
            resolve_webseed(&cfg(Some("https://index.example/webseed/"), true), bound).as_deref(),
            Some("https://index.example/webseed/")
        );
        assert!(resolve_webseed(&cfg(Some("ftp://index.example/webseed/"), true), bound).is_none());
    }

    #[test]
    fn unspecified_bind_does_not_invent_a_url() {
        let cfg = cfg(None, true);
        assert!(resolve_webseed(&cfg, "0.0.0.0:8080".parse().unwrap()).is_none());
        assert!(resolve_webseed(&cfg, "[::]:8080".parse().unwrap()).is_none());
        assert_eq!(
            resolve_webseed(&cfg, "127.0.0.1:9".parse().unwrap()).as_deref(),
            Some("http://127.0.0.1:9/webseed/")
        );
        assert_eq!(
            resolve_webseed(&cfg, "[::1]:9".parse().unwrap()).as_deref(),
            Some("http://[::1]:9/webseed/")
        );
    }

    #[test]
    fn chunk_paths() {
        assert_eq!(
            parse_chunk_path("s00000000000000000001/c0000000002"),
            Some((1, 2))
        );
        assert!(parse_chunk_path("s0000000000000000000/c0000000001").is_none());
        assert!(parse_chunk_path("s99999999999999999999/c0000000000").is_none());
        assert!(parse_chunk_path("~manifest.ixsm").is_none());
        assert!(parse_chunk_path("s00000000000000000001/c0000000001/").is_none());
    }
}
