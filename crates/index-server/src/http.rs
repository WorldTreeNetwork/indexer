//! HTTP API: signed manifest, content-addressed chunks, point lookups, health.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use bytes::Bytes;
use index_format::{ChunkId, Record};
use serde::Serialize;

use crate::state::{hex, unhex, AppState, ChunkHandle, Snapshot};
use crate::store::ChunkFault;

/// Header carrying the served manifest sequence on manifest and lookup responses.
pub const SEQUENCE_HEADER: &str = "x-manifest-sequence";
/// Cache policy of content-addressed chunks.
pub const IMMUTABLE: &str = "public, max-age=31536000, immutable";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/manifest", get(manifest))
        .route("/chunks/{root}", get(chunk))
        .route("/v1/items/{identifier}", get(item))
        .route("/v1/infohash/{hex}", get(by_infohash))
        .route("/healthz", get(healthz))
        .route("/v1/catalog", get(catalog))
}

/// JSON shape of one record.
#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct RecordJson {
    pub identifier: String,
    /// 40 lowercase hex.
    pub infohash: String,
    pub title: String,
    pub size: u64,
    pub mediatype: String,
    pub collections: Vec<String>,
}

impl From<Record> for RecordJson {
    fn from(r: Record) -> Self {
        RecordJson {
            identifier: r.identifier,
            infohash: hex(&r.infohash),
            title: r.title,
            size: r.size,
            mediatype: r.mediatype,
            collections: r.collections,
        }
    }
}

fn error(status: StatusCode, msg: impl Into<String>) -> Response {
    #[derive(Serialize)]
    struct E {
        error: String,
    }
    (status, Json(E { error: msg.into() })).into_response()
}

fn seq_header(s: &Snapshot) -> (&'static str, HeaderValue) {
    (SEQUENCE_HEADER, HeaderValue::from(s.sequence()))
}

/// RFC 9110 If-None-Match (weak comparison) against one strong ETag.
fn none_match(headers: &HeaderMap, etag: &str) -> bool {
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .any(|v| {
            v.split(',')
                .map(str::trim)
                .any(|t| t == "*" || t.strip_prefix("W/").unwrap_or(t) == etag)
        })
}

async fn manifest(State(st): State<AppState>, headers: HeaderMap) -> Response {
    let snap = st.current();
    let etag = format!("\"{}\"", snap.id_hex());
    let common = [
        (
            header::ETAG.as_str(),
            HeaderValue::from_str(&etag).expect("hex etag"),
        ),
        (
            header::CACHE_CONTROL.as_str(),
            HeaderValue::from_static("no-cache"),
        ),
        seq_header(&snap),
    ];
    if none_match(&headers, &etag) {
        return (StatusCode::NOT_MODIFIED, common).into_response();
    }
    let body = snap.signed().clone();
    (
        StatusCode::OK,
        common,
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/octet-stream"),
            ),
            (header::CONTENT_LENGTH, HeaderValue::from(body.len())),
        ],
        Body::from(body),
    )
        .into_response()
}

/// A parsed `Range` header against a body of known length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeReq {
    /// No usable range: serve the whole body.
    Full,
    /// Inclusive byte range.
    Partial(u64, u64),
    Unsatisfiable,
}

/// Single-range parsing (RFC 9110 §14). Several ranges or a malformed value
/// mean the whole body.
pub fn parse_range(v: &str, len: u64) -> RangeReq {
    let Some(spec) = v.trim().strip_prefix("bytes=") else {
        return RangeReq::Full;
    };
    if spec.contains(',') {
        return RangeReq::Full;
    }
    let Some((a, b)) = spec.trim().split_once('-') else {
        return RangeReq::Full;
    };
    let (a, b) = (a.trim(), b.trim());
    if a.is_empty() {
        let Ok(n) = b.parse::<u64>() else {
            return RangeReq::Full;
        };
        if n == 0 || len == 0 {
            return RangeReq::Unsatisfiable;
        }
        return RangeReq::Partial(len.saturating_sub(n), len - 1);
    }
    let Ok(start) = a.parse::<u64>() else {
        return RangeReq::Full;
    };
    let end = if b.is_empty() {
        u64::MAX
    } else {
        match b.parse::<u64>() {
            Ok(e) if e >= start => e,
            _ => return RangeReq::Full,
        }
    };
    if start >= len {
        return RangeReq::Unsatisfiable;
    }
    RangeReq::Partial(start, end.min(len - 1))
}

fn entity_headers(etag: &str, cache_control: &str) -> [(header::HeaderName, HeaderValue); 3] {
    [
        (header::ETAG, HeaderValue::from_str(etag).expect("etag")),
        (
            header::CACHE_CONTROL,
            HeaderValue::from_str(cache_control).expect("cache-control"),
        ),
        (header::ACCEPT_RANGES, HeaderValue::from_static("bytes")),
    ]
}

/// 304 when `If-None-Match` hits, before any chunk is hashed.
pub(crate) fn not_modified(
    headers: &HeaderMap,
    etag: &str,
    cache_control: &str,
) -> Option<Response> {
    if !none_match(headers, etag) {
        return None;
    }
    Some(
        (
            StatusCode::NOT_MODIFIED,
            entity_headers(etag, cache_control),
        )
            .into_response(),
    )
}

/// Verified bytes of one chunk. `Err` is the 500 the chunk route returns today.
pub(crate) async fn load_verified(h: ChunkHandle) -> Result<Bytes, Response> {
    let bytes = if h.is_verified() {
        // Hot path: no hashing; ask for readahead so the socket write finds pages resident.
        h.will_need();
        h.verified_bytes()
    } else {
        // First use: hash (and fault in) on the blocking pool, not the runtime.
        let h2 = h.clone();
        match tokio::task::spawn_blocking(move || h2.verified_bytes()).await {
            Ok(r) => r,
            Err(_) => {
                return Err(error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "verification task failed",
                ))
            }
        }
    };
    match bytes {
        Ok(b) => Ok(b),
        Err(ChunkFault::Corrupt) => Err(error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "chunk failed verification; not served",
        )),
    }
}

/// 200 / 206 / 416 for an already-loaded body. Does not check `If-None-Match`.
pub(crate) fn bytes_response(
    body: Bytes,
    etag: &str,
    cache_control: &str,
    headers: &HeaderMap,
) -> Response {
    let len = body.len() as u64;
    let common = entity_headers(etag, cache_control);
    let range = match headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        None => RangeReq::Full,
        Some(r) => {
            let if_range_ok = match headers.get(header::IF_RANGE) {
                None => true,
                Some(v) => v.as_bytes() == etag.as_bytes(),
            };
            if if_range_ok {
                parse_range(r, len)
            } else {
                RangeReq::Full
            }
        }
    };
    let octet = (
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    match range {
        RangeReq::Full => (
            StatusCode::OK,
            common,
            [octet, (header::CONTENT_LENGTH, HeaderValue::from(len))],
            Body::from(body),
        )
            .into_response(),
        RangeReq::Partial(a, b) => {
            let part = body.slice(a as usize..=b as usize);
            let cr = HeaderValue::from_str(&format!("bytes {a}-{b}/{len}")).expect("ascii");
            (
                StatusCode::PARTIAL_CONTENT,
                common,
                [
                    octet,
                    (header::CONTENT_LENGTH, HeaderValue::from(part.len())),
                    (header::CONTENT_RANGE, cr),
                ],
                Body::from(part),
            )
                .into_response()
        }
        RangeReq::Unsatisfiable => {
            let cr = HeaderValue::from_str(&format!("bytes */{len}")).expect("ascii");
            (
                StatusCode::RANGE_NOT_SATISFIABLE,
                common,
                [(header::CONTENT_RANGE, cr)],
            )
                .into_response()
        }
    }
}

async fn chunk(
    State(st): State<AppState>,
    Path(root): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Some(id) = unhex::<32>(&root).map(ChunkId) else {
        return error(StatusCode::BAD_REQUEST, "chunk root must be 64 hex digits");
    };
    let snap = st.current();
    let Some(h) = snap.chunk(&id) else {
        return error(StatusCode::NOT_FOUND, "chunk not in the current manifest");
    };
    drop(snap); // the handle keeps its pack (and mapping) alive
    let etag = format!("\"{}\"", id.to_hex());
    if let Some(resp) = not_modified(&headers, &etag, IMMUTABLE) {
        return resp;
    }
    let body = match load_verified(h).await {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    bytes_response(body, &etag, IMMUTABLE, &headers)
}

/// Run a lookup on the blocking pool against one snapshot.
async fn lookup<T: Send + 'static>(
    snap: Arc<Snapshot>,
    f: impl FnOnce(&Snapshot) -> index_format::Result<T> + Send + 'static,
) -> Result<T, Response> {
    match tokio::task::spawn_blocking(move || f(&snap)).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => {
            tracing::error!(error = %e, "lookup failed");
            Err(error(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("index error: {e}"),
            ))
        }
        Err(_) => Err(error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "lookup task failed",
        )),
    }
}

fn json_with_seq<T: Serialize>(snap: &Snapshot, v: T) -> Response {
    (
        StatusCode::OK,
        [
            seq_header(snap),
            (
                header::CACHE_CONTROL.as_str(),
                HeaderValue::from_static("no-cache"),
            ),
        ],
        Json(v),
    )
        .into_response()
}

async fn item(State(st): State<AppState>, Path(identifier): Path<String>) -> Response {
    let snap = st.current();
    match lookup(snap.clone(), move |s| s.index().get(&identifier)).await {
        Ok(Some(r)) => json_with_seq(&snap, RecordJson::from(r)),
        Ok(None) => error(StatusCode::NOT_FOUND, "no such item"),
        Err(resp) => resp,
    }
}

async fn by_infohash(State(st): State<AppState>, Path(h): Path<String>) -> Response {
    let Some(h) = unhex::<20>(&h) else {
        return error(StatusCode::BAD_REQUEST, "infohash must be 40 hex digits");
    };
    let snap = st.current();
    match lookup(snap.clone(), move |s| s.index().find_by_infohash(&h)).await {
        Ok(v) if v.is_empty() => error(StatusCode::NOT_FOUND, "no item with this infohash"),
        Ok(v) => json_with_seq(
            &snap,
            v.into_iter().map(RecordJson::from).collect::<Vec<_>>(),
        ),
        Err(resp) => resp,
    }
}

/// One segment in the catalog summary.
#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct SegmentJson {
    pub seq: u64,
    pub first: String,
    pub last: String,
    /// Entries, tombstones included.
    pub entries: u32,
    pub chunks: usize,
}

/// The served manifest as JSON (`GET /v1/catalog`), for browsers that show
/// the catalog without decoding the signed manifest. `/manifest` stays the
/// verifiable source.
#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct CatalogJson {
    pub sequence: u64,
    /// Manifest id, 64 hex.
    pub manifest: String,
    /// Publisher Ed25519 public key, 64 hex.
    pub publisher: String,
    pub created_unix: u64,
    pub chunk_size: u32,
    /// Sum of segment entries (tombstones and superseded records included).
    pub entries: u64,
    pub chunks: usize,
    /// Sum of segment stream lengths: the catalog's size on the wire.
    pub bytes: u64,
    pub segments: Vec<SegmentJson>,
}

async fn catalog(State(st): State<AppState>) -> Response {
    let snap = st.current();
    let m = snap.manifest();
    let segments: Vec<SegmentJson> = m
        .segments
        .iter()
        .map(|d| SegmentJson {
            seq: d.seq,
            first: d.min_id.clone(),
            last: d.max_id.clone(),
            entries: d.record_count,
            chunks: d.chunks.len(),
        })
        .collect();
    let body = CatalogJson {
        sequence: m.sequence,
        manifest: snap.id_hex(),
        publisher: hex(&m.publisher),
        created_unix: m.created_unix,
        chunk_size: m.chunk_size,
        entries: m.segments.iter().map(|d| u64::from(d.record_count)).sum(),
        chunks: snap.chunk_count(),
        bytes: m.segments.iter().map(|d| d.stream_len).sum(),
        segments,
    };
    json_with_seq(&snap, body)
}

async fn healthz(State(st): State<AppState>) -> Response {
    let s = st.current();
    Json(serde_json::json!({
        "status": "ok",
        "sequence": s.sequence(),
        "manifest": s.id_hex(),
        "segments": s.manifest().segments.len(),
        "chunks": s.chunk_count(),
    }))
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        use RangeReq::*;
        assert_eq!(parse_range("bytes=0-9", 100), Partial(0, 9));
        assert_eq!(parse_range("bytes=90-", 100), Partial(90, 99));
        assert_eq!(parse_range("bytes=90-200", 100), Partial(90, 99));
        assert_eq!(parse_range("bytes=-10", 100), Partial(90, 99));
        assert_eq!(parse_range("bytes=-200", 100), Partial(0, 99));
        assert_eq!(parse_range("bytes=100-", 100), Unsatisfiable);
        assert_eq!(parse_range("bytes=-0", 100), Unsatisfiable);
        assert_eq!(parse_range("bytes=5-1", 100), Full);
        assert_eq!(parse_range("bytes=0-1,5-6", 100), Full);
        assert_eq!(parse_range("items=0-1", 100), Full);
        assert_eq!(parse_range("bytes=x-1", 100), Full);
    }

    #[test]
    fn if_none_match() {
        let mut h = HeaderMap::new();
        h.insert(
            header::IF_NONE_MATCH,
            HeaderValue::from_static("W/\"ab\", \"cd\""),
        );
        assert!(none_match(&h, "\"ab\""));
        assert!(none_match(&h, "\"cd\""));
        assert!(!none_match(&h, "\"ef\""));
    }
}
