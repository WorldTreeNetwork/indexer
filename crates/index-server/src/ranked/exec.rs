//! The one ranked execution path shared by `/v1/search` and Torznab
//! (`openspec/changes/archive/2026-12-08-update-torznab-ranked/design.md`,
//! decision 1): admission, then
//! one blocking closure that owns the permit and scores, then hydrates the
//! page from the caller's edition inside one chunk budget, dropping hits the
//! served manifest no longer holds or the filter no longer keeps (no refill).
//! Each caller maps the [`Outcome`] to its own response.

use std::sync::Arc;

use index_format::Record;

use super::query::{Filter, Ranked};
use super::{RankedReader, Stage};
use crate::state::{with_chunk_budget, AppState, Snapshot};
use crate::torznab::ScanFail;

/// What a ranked request asks for.
pub(crate) struct Request {
    pub q: String,
    pub filter: Filter,
    /// Aggregate per-mediatype counts (`/v1/search` only).
    pub counts: bool,
    pub offset: u64,
    pub limit: u64,
}

/// How a ranked request ended.
pub(crate) enum Outcome {
    /// Scored and hydrated. With `hits.too_deep` the page is empty.
    Page {
        hits: Ranked,
        records: Vec<Record>,
    },
    /// The admission queue was full.
    Busy,
    /// Hydration spent the chunk budget; partial records were discarded.
    Budget,
    ShuttingDown,
    /// Scoring or a record read failed.
    Index(String),
    /// The blocking task panicked or was cancelled.
    Task,
}

/// What the shared ranked path reads. A title query and the edition feed
/// share admission, hydration and the stale re-check. They do not share the
/// query: an empty analyzed-term list stays "no title hits".
enum Read {
    Title(Request),
    /// Catalogue segment sequence descending, identifier ascending.
    Edition {
        filter: Filter,
        offset: u64,
        limit: u64,
    },
}

/// Run one ranked request against `reader` and `snap`, both taken from the
/// caller's one [`Edition`](super::Edition).
pub(crate) async fn execute(
    st: &AppState,
    snap: Arc<Snapshot>,
    reader: Arc<RankedReader>,
    req: Request,
) -> Outcome {
    finish(st, snap, reader, Read::Title(req)).await
}

/// The empty-Torznab feed: same admission and hydration as [`execute`],
/// ordered by catalogue edition.
pub(crate) async fn execute_by_edition(
    st: &AppState,
    snap: Arc<Snapshot>,
    reader: Arc<RankedReader>,
    filter: Filter,
    offset: u64,
    limit: u64,
) -> Outcome {
    finish(
        st,
        snap,
        reader,
        Read::Edition {
            filter,
            offset,
            limit,
        },
    )
    .await
}

async fn finish(
    st: &AppState,
    snap: Arc<Snapshot>,
    reader: Arc<RankedReader>,
    read: Read,
) -> Outcome {
    let admission = match st.torznab().admit().await {
        Ok(a) => a,
        Err(ScanFail::Busy) => return Outcome::Busy,
        Err(_) => return Outcome::ShuttingDown,
    };
    let budget = st.torznab().cfg.search_budget_chunks;
    let depth = st.ranked().cfg.max_depth;
    let st2 = st.clone();
    let res = tokio::task::spawn_blocking(move || {
        let _entered = admission.enter(); // released when this closure ends
        let (hits, filter) = match read {
            Read::Title(req) => {
                let filter = req.filter.clone();
                let hits = match reader.query(
                    &req.q,
                    &req.filter,
                    req.counts,
                    req.offset,
                    req.limit,
                    depth,
                ) {
                    Ok(h) => h,
                    Err(e) => return Outcome::Index(format!("search index error: {e}")),
                };
                (hits, filter)
            }
            Read::Edition {
                filter,
                offset,
                limit,
            } => {
                let hits = match reader.by_edition(&filter, offset, limit, depth) {
                    Ok(h) => h,
                    Err(e) => return Outcome::Index(format!("search index error: {e}")),
                };
                (hits, filter)
            }
        };
        st2.ranked().hook(Stage::Hydrating);
        if hits.too_deep {
            return Outcome::Page {
                hits,
                records: Vec::new(),
            };
        }
        // Hydrate sequentially on this thread: the chunk budget is thread-local.
        let (recs, exhausted) = with_chunk_budget(budget, || {
            let mut recs = Vec::with_capacity(hits.page.len());
            for id in &hits.page {
                match snap.index().get(id) {
                    // Only `Ok(None)` means "no longer held".
                    Ok(None) => {}
                    Ok(Some(r)) => {
                        if filter.keeps(&r) {
                            recs.push(r);
                        }
                    }
                    Err(e) => return Err(e),
                }
            }
            Ok(recs)
        });
        if exhausted {
            return Outcome::Budget;
        }
        match recs {
            Ok(records) => Outcome::Page { hits, records },
            Err(e) => Outcome::Index(format!("index error: {e}")),
        }
    })
    .await;
    res.unwrap_or(Outcome::Task)
}
