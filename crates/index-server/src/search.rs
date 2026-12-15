//! JSON title search for the website (`GET /v1/search`).
//! Contract: `openspec/changes/add-serve-json-search/`, ranked by
//! `openspec/specs/serve-http/spec.md`.
//!
//! Exact lookups first (a 40-hex infohash, or one token equal to an
//! identifier); otherwise the ranked title index when one is published
//! (BM25 order, exact totals and counts, pages hydrated from the served
//! snapshot), else the Torznab title scan, shared limiter included, with
//! per-mediatype counts over the scanned window. A request loads one
//! [`Edition`](crate::ranked::Edition) before admission and uses only it.

use std::collections::{BTreeMap, HashMap};

use axum::extract::{Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use index_format::{tokenize, Record};
use serde::Serialize;

use std::sync::Arc;

use crate::http::{RecordJson, SEQUENCE_HEADER};
use crate::ranked::exec::{self, Outcome};
use crate::ranked::query::Filter;
use crate::ranked::RankedReader;
use crate::state::{unhex, AppState, Snapshot};
use crate::torznab::{scan_titles, ScanFail, MAX_TOKENS};

pub const LIMIT_DEFAULT: usize = 25;
pub const LIMIT_MAX: usize = 100;

pub fn routes() -> Router<AppState> {
    Router::new().route("/v1/search", get(search))
}

#[derive(Debug, Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct SearchJson {
    pub records: Vec<RecordJson>,
    pub total: u64,
    pub total_is_lower_bound: bool,
    pub offset: u64,
    pub limit: u64,
    /// Matches per mediatype (`""` is unclassified): every match when ranked,
    /// the scanned window otherwise.
    pub counts: BTreeMap<String, u64>,
    /// `infohash` or `identifier` when the query resolved directly.
    pub exact: Option<String>,
    /// `window`, `budget`, `busy` or `depth` when the answer is incomplete.
    pub truncated: Option<String>,
    /// The answer came from the ranked title index.
    pub ranked: bool,
    /// Manifest sequence the ranking reflects (null on lookups and the scan).
    pub search_sequence: Option<u64>,
}

fn bad(msg: &str) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(serde_json::json!({ "error": msg })),
    )
        .into_response()
}

fn num(p: &HashMap<String, String>, k: &str, d: u64) -> Result<u64, Response> {
    match p.get(k).map(|s| s.trim()).filter(|s| !s.is_empty()) {
        None => Ok(d),
        Some(v) => v
            .parse::<u64>()
            .map_err(|_| bad(&format!("{k} must be a non-negative integer"))),
    }
}

/// The mediatype filter: `None` for all, `Some("")` for unclassified.
fn mediatype(p: &HashMap<String, String>) -> Option<String> {
    match p.get("type").map(|s| s.trim()) {
        None | Some("") | Some("all") => None,
        Some("unclassified") => Some(String::new()),
        Some(t) => Some(t.to_string()),
    }
}

fn counts_of(recs: &[Record]) -> BTreeMap<String, u64> {
    let mut m = BTreeMap::new();
    for r in recs {
        *m.entry(r.mediatype.clone()).or_insert(0) += 1;
    }
    m
}

async fn search(State(st): State<AppState>, Query(p): Query<HashMap<String, String>>) -> Response {
    let library_mode = match p.get("mode").map(String::as_str) {
        None | Some("") | Some("title") => false,
        Some("library") => true,
        _ => return crate::library::http::bad("mode must be title or library"),
    };
    let library_params = if library_mode {
        match crate::library::http::Parameters::parse(&p) {
            Ok(v) => Some(v),
            Err(e) => return e,
        }
    } else {
        None
    };
    let offset = match num(&p, "offset", 0) {
        Ok(v) => v,
        Err(e) => {
            return if library_mode {
                crate::library::http::no_store(e)
            } else {
                e
            }
        }
    };
    let limit = match num(&p, "limit", LIMIT_DEFAULT as u64) {
        Ok(v) => v.min(LIMIT_MAX as u64),
        Err(e) => {
            return if library_mode {
                crate::library::http::no_store(e)
            } else {
                e
            }
        }
    };
    let kind = mediatype(&p);
    let q = p.get("q").map(|s| s.trim().to_string()).unwrap_or_default();
    let tokens = tokenize(&q).len();
    if tokens > MAX_TOKENS {
        let e = bad(&format!("q has more than {MAX_TOKENS} terms"));
        return if library_mode {
            crate::library::http::no_store(e)
        } else {
            e
        };
    }
    // One edition for the whole request, loaded before admission.
    let ed = st.edition();
    let snap = ed.snapshot.clone();
    let mut out = SearchJson {
        records: Vec::new(),
        total: 0,
        total_is_lower_bound: false,
        offset,
        limit,
        counts: BTreeMap::new(),
        exact: None,
        truncated: None,
        ranked: false,
        search_sequence: None,
    };

    // Exact lookups: an infohash, or a single token naming an identifier.
    let exact = if let Some(h) = unhex::<20>(&q) {
        let s = snap.clone();
        Some((
            "infohash",
            tokio::task::spawn_blocking(move || s.index().find_by_infohash(&h)).await,
        ))
    } else if !q.is_empty() && !q.contains(char::is_whitespace) {
        let (s, id) = (snap.clone(), q.clone());
        let hit = tokio::task::spawn_blocking(move || {
            s.index()
                .get(&id)
                .map(|r| r.into_iter().collect::<Vec<Record>>())
        })
        .await;
        match hit {
            Ok(Ok(ref v)) if v.is_empty() => None,
            other => Some(("identifier", other)),
        }
    } else {
        None
    };
    if let Some((how, res)) = exact {
        let recs: Vec<Record> = match res {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => {
                tracing::error!(error = %e, "search lookup failed");
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({ "error": format!("index error: {e}") })),
                )
                    .into_response();
            }
            Err(_) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({ "error": "lookup task failed" })),
                )
                    .into_response()
            }
        };
        out.exact = Some(how.to_string());
        out.counts = counts_of(&recs);
        let kept: Vec<Record> = recs
            .into_iter()
            .filter(|r| kind.as_ref().is_none_or(|k| &r.mediatype == k))
            .collect();
        out.total = kept.len() as u64;
        out.records = page_of(kept, offset, limit);
        return respond(&snap, out, library_mode);
    }

    if tokens == 0 {
        if library_params
            .as_ref()
            .is_some_and(|p| p.has_metadata_filters)
        {
            return crate::library::http::bad("year and language filters need a query");
        }
        if kind.is_some() {
            if let Some(reader) = ed.ranked.clone() {
                return ranked(&st, snap, reader, String::new(), kind, out, library_mode).await;
            }
        }
        return respond(&snap, out, library_mode);
    }
    if let Some(params) = library_params {
        return crate::library::http::ranked(&st, ed, q, params, out).await;
    }
    if let Some(reader) = ed.ranked.clone() {
        return ranked(&st, snap, reader, q, kind, out, false).await;
    }
    if limit == 0 {
        return respond(&snap, out, library_mode);
    }
    let window = st.torznab().cfg.max_window;
    // Always scan the whole window: counts and the type filter need every match.
    let n = window.checked_add(1).expect("max_window is clamped");
    let (recs, complete) = match scan_titles(&st, snap.clone(), q, n).await {
        Ok(v) => v,
        Err(ScanFail::Busy) => {
            out.truncated = Some("busy".into());
            return respond(&snap, out, library_mode);
        }
        Err(ScanFail::Budget) => {
            out.truncated = Some("budget".into());
            return respond(&snap, out, library_mode);
        }
        Err(ScanFail::ShuttingDown) => {
            return (StatusCode::SERVICE_UNAVAILABLE, "shutting down").into_response()
        }
        Err(ScanFail::Index(e)) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": format!("index error: {e}") })),
            )
                .into_response()
        }
        Err(ScanFail::Task) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "search task failed" })),
            )
                .into_response()
        }
    };
    out.counts = counts_of(&recs);
    let kept: Vec<Record> = recs
        .into_iter()
        .filter(|r| kind.as_ref().is_none_or(|k| &r.mediatype == k))
        .collect();
    out.total = kept.len() as u64;
    out.total_is_lower_bound = !complete;
    if !complete {
        out.truncated = Some("window".into());
    }
    out.records = page_of(kept, offset, limit);
    respond(&snap, out, library_mode)
}

fn page_of(recs: Vec<Record>, offset: u64, limit: u64) -> Vec<RecordJson> {
    recs.into_iter()
        .skip(usize::try_from(offset).unwrap_or(usize::MAX))
        .take(usize::try_from(limit).unwrap_or(usize::MAX))
        .map(RecordJson::from)
        .collect()
}

fn server_error(msg: String) -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(serde_json::json!({ "error": msg })),
    )
        .into_response()
}

/// The ranked path (design decisions 5-8): the shared ranked execution
/// (admission, scoring with counts, budgeted hydration) on this request's
/// edition, mapped to JSON.
async fn ranked(
    st: &AppState,
    snap: Arc<Snapshot>,
    reader: Arc<RankedReader>,
    q: String,
    kind: Option<String>,
    mut out: SearchJson,
    library_mode: bool,
) -> Response {
    let browse = q.is_empty();
    out.ranked = !browse;
    out.search_sequence = Some(reader.sequence());
    let browse_kind = kind.clone();
    let req = exec::Request {
        q,
        filter: kind.map_or(Filter::All, Filter::Mediatype),
        counts: true,
        offset: out.offset,
        limit: out.limit,
    };
    let outcome = if browse {
        exec::execute_by_edition(st, snap.clone(), reader, req.filter, out.offset, out.limit).await
    } else {
        exec::execute(st, snap.clone(), reader, req).await
    };
    match outcome {
        Outcome::Page { hits, records } => {
            out.total = hits.total;
            out.counts = if browse {
                BTreeMap::from([(browse_kind.expect("hall requires a mediatype"), hits.total)])
            } else {
                hits.counts
            };
            if hits.too_deep {
                out.truncated = Some("depth".into());
            }
            out.records = records.into_iter().map(RecordJson::from).collect();
            respond(&snap, out, library_mode)
        }
        Outcome::Busy => {
            out.truncated = Some("busy".into());
            respond(&snap, out, library_mode)
        }
        Outcome::Budget => {
            tracing::warn!("ranked search over its chunk budget; returning no records");
            out.truncated = Some("budget".into());
            respond(&snap, out, library_mode)
        }
        Outcome::ShuttingDown => (StatusCode::SERVICE_UNAVAILABLE, "shutting down").into_response(),
        Outcome::Index(e) => {
            tracing::error!(error = %e, "ranked search failed");
            server_error(e)
        }
        Outcome::Task => server_error("search task failed".into()),
    }
}

fn respond(snap: &Snapshot, out: SearchJson, library_mode: bool) -> Response {
    if library_mode {
        return crate::library::http::respond(snap, out, None);
    }
    (
        StatusCode::OK,
        [
            (SEQUENCE_HEADER, HeaderValue::from(snap.sequence())),
            (
                header::CACHE_CONTROL.as_str(),
                HeaderValue::from_static("no-cache"),
            ),
        ],
        Json(out),
    )
        .into_response()
}
