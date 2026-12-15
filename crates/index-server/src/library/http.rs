//! Explicit library HTTP protocol; unsigned context never enters RecordJson.
use super::ranking::{Filters, Mode, MAX_DEPTH, POLICY};
use crate::{
    http::{RecordJson, SEQUENCE_HEADER},
    search::SearchJson,
    state::{with_chunk_budget, AppState, Snapshot},
    torznab::ScanFail,
    Edition,
};
use axum::{
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, sync::Arc};
use tantivy::{collector::TopDocs, query::TermQuery, schema::IndexRecordOption, Term};
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Year {
    pub min: u16,
    pub max: u16,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct FilterEcho {
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub year: Option<Year>,
    pub languages: Vec<String>,
}
#[derive(Clone, Debug)]
pub struct Parameters {
    pub filters: FilterEcho,
    pub identity: Option<String>,
    pub has_metadata_filters: bool,
    pub facets: Vec<String>,
}
pub fn no_store(mut r: Response) -> Response {
    r.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}
pub fn bad(msg: &str) -> Response {
    no_store(
        (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error":msg})),
        )
            .into_response(),
    )
}
impl Parameters {
    #[allow(clippy::result_large_err)]
    pub fn parse(p: &HashMap<String, String>) -> Result<Self, Response> {
        if p.get("type").is_some_and(|s| s.len() > 128) {
            return Err(bad("type exceeds 128 UTF-8 bytes"));
        }
        if p.get("q").is_some_and(|s| s.len() > 4096) {
            return Err(bad("q exceeds 4096 UTF-8 bytes"));
        }
        let kind = match p.get("type").map(|s| s.trim()) {
            None | Some("") | Some("all") => None,
            Some("unclassified") => Some(String::new()),
            Some(s) => Some(s.to_owned()),
        };
        let number = |s: &str| -> Option<u16> {
            if s.is_empty() || !s.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            s.parse::<u16>().ok().filter(|y| (1..=9999).contains(y))
        };
        let year = if let Some(raw) = p.get("year") {
            let s = raw.trim();
            let pair = if let Some((lo, hi)) = s.split_once('-') {
                let low = if lo.is_empty() { Some(1) } else { number(lo) };
                let high = if hi.is_empty() {
                    Some(9999)
                } else {
                    number(hi)
                };
                if lo.is_empty() && hi.is_empty() {
                    None
                } else {
                    low.zip(high)
                }
            } else {
                number(s).map(|y| (y, y))
            };
            match pair {
                Some((min, max)) if min <= max => Some(Year { min, max }),
                _ => return Err(bad("year must be Y, LO-HI, LO- or -HI within 1..9999")),
            }
        } else {
            None
        };
        let mut languages = Vec::new();
        if let Some(raw) = p.get("language") {
            let items: Vec<_> = raw.split(',').collect();
            if items.len() > 32 {
                return Err(bad("language exceeds 32 input items"));
            }
            for value in items {
                let code = value.trim().to_ascii_lowercase();
                if code.is_empty()
                    || code.len() > 16
                    || !code
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                {
                    return Err(bad(
                        "language must contain nonempty ASCII codes of at most 16 characters",
                    ));
                }
                if !languages.contains(&code) {
                    languages.push(code);
                }
            }
        }
        let mut facets = Vec::new();
        if let Some(raw) = p.get("facets") {
            let items: Vec<_> = raw.split(',').collect();
            if items.len() > 8 {
                return Err(bad("facets exceeds eight input items"));
            }
            for item in items {
                let name = item.trim().to_ascii_lowercase();
                if !matches!(name.as_str(), "language" | "year") {
                    return Err(bad("facets must contain language or year"));
                }
                if !facets.contains(&name) {
                    facets.push(name);
                }
            }
        }
        let identity = p.get("identity").cloned();
        Ok(Self {
            filters: FilterEcho {
                kind,
                year,
                languages,
            },
            identity,
            facets,
            has_metadata_filters: p.contains_key("year") || p.contains_key("language"),
        })
    }
    fn ranking_filters(&self) -> Filters {
        Filters {
            mediatype: self.filters.kind.clone(),
            years: self.filters.year.as_ref().map(|y| (y.min, y.max)),
            languages: self.filters.languages.clone(),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Matched {
    pub term: String,
    pub fields: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Context {
    pub identifier: String,
    pub tier: String,
    pub metadata: String,
    pub creators: Vec<String>,
    pub creators_truncated: bool,
    pub year: Option<u16>,
    pub languages: Vec<String>,
    pub matched: Vec<Matched>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LibraryJson {
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub facets: Option<serde_json::Value>,
    pub policy: String,
    pub generation: String,
    pub page_identity: String,
    pub source_generation: u64,
    pub strong_total: u64,
    pub weak_total: u64,
    pub filters: FilterEcho,
    pub context: Vec<Context>,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Answer {
    #[serde(flatten)]
    pub search: SearchJson,
    pub mode: String,
    pub library: Option<LibraryJson>,
}
fn object(reader: &super::Reader, params: &Parameters) -> LibraryJson {
    LibraryJson {
        facets: if params.facets.is_empty() {
            None
        } else {
            Some(serde_json::Value::Null)
        },
        policy: POLICY.into(),
        generation: reader.generation().into(),
        page_identity: format!("{POLICY}:{}", reader.generation()),
        source_generation: reader.payload().source.generation,
        strong_total: 0,
        weak_total: 0,
        filters: params.filters.clone(),
        context: vec![],
    }
}
pub fn respond(snap: &Snapshot, out: SearchJson, library: Option<LibraryJson>) -> Response {
    (
        StatusCode::OK,
        [
            (SEQUENCE_HEADER, HeaderValue::from(snap.sequence())),
            (
                header::CACHE_CONTROL.as_str(),
                HeaderValue::from_static("no-cache"),
            ),
        ],
        Json(Answer {
            search: out,
            mode: "library".into(),
            library,
        }),
    )
        .into_response()
}
fn unavailable(snap: &Snapshot, reason: &str) -> Response {
    no_store((StatusCode::SERVICE_UNAVAILABLE,[(SEQUENCE_HEADER,HeaderValue::from(snap.sequence()))],Json(serde_json::json!({"error":"library_unavailable","mode":"library","reason":reason,"retry":"title"}))).into_response())
}
fn error(message: String) -> Response {
    no_store(
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error":message})),
        )
            .into_response(),
    )
}
enum Work {
    Page(Box<(SearchJson, LibraryJson)>),
    Stale,
    Index(String),
    Budget,
}
pub async fn ranked(
    st: &AppState,
    ed: Arc<Edition>,
    text: String,
    params: Parameters,
    mut out: SearchJson,
) -> Response {
    let Some(reader) = ed.library.clone() else {
        return unavailable(
            &ed.snapshot,
            if st.library().enabled() {
                "not_ready"
            } else {
                "not_configured"
            },
        );
    };
    // Analysis requires no searcher and does not bypass per-query acquisition.
    if crate::ranked::schema::analyze(&reader.index, &text).len() > 16 {
        return bad("q has more than 16 analyzed terms");
    }
    let current = object(&reader, &params);
    if params
        .identity
        .as_ref()
        .is_some_and(|id| id != &current.page_identity)
    {
        out.ranked = true;
        out.search_sequence = Some(reader.sequence());
        out.truncated = Some("generation".into());
        return respond(&ed.snapshot, out, Some(current));
    }
    let admission = match st.torznab().admit().await {
        Ok(a) => a,
        Err(ScanFail::Busy) => {
            out.truncated = Some("busy".into());
            return respond(&ed.snapshot, out, None);
        }
        Err(_) => return (StatusCode::SERVICE_UNAVAILABLE, "shutting down").into_response(),
    };
    let facet_limit = st.library().cfg.facet_max_docs;
    let budget = st.torznab().cfg.search_budget_chunks;
    let depth = st.ranked().cfg.max_depth.min(MAX_DEPTH);
    let st2 = st.clone();
    let snap = ed.snapshot.clone();
    let original_offset = out.offset;
    let original_limit = out.limit;
    let result = tokio::task::spawn_blocking(move || {
        let _permit = admission.enter();
        let q = match reader.acquire(&ed.snapshot) {
            Ok(q) => q,
            Err(_) => return Work::Stale,
        };
        let too_deep = out
            .offset
            .checked_add(out.limit)
            .is_none_or(|end| end > depth);
        let (offset, limit) = if too_deep {
            (0, 0)
        } else {
            (out.offset, out.limit)
        };
        let hits = match q.rank(
            &text,
            &params.ranking_filters(),
            Mode::Blended,
            offset,
            limit,
        ) {
            Ok(h) => h,
            Err(e) => return Work::Index(format!("library index error: {e}")),
        };
        let terms = q.analyze(&text);
        let mut library = object(&reader, &params);
        library.strong_total = hits.strong_total;
        library.weak_total = hits.weak_total;
        out.ranked = true;
        out.search_sequence = Some(reader.sequence());
        out.total = hits.total;
        out.counts = hits.counts;
        if too_deep {
            out.truncated = Some("depth".into());
        }
        st2.ranked().hook(crate::ranked::Stage::Hydrating);
        let (hydrated, exhausted) = with_chunk_budget(budget, || -> anyhow::Result<()> {
            for (i, id) in hits.records.iter().enumerate() {
                let Some(record) = ed.snapshot.index().get(id)? else {
                    continue;
                };
                if params
                    .filters
                    .kind
                    .as_ref()
                    .is_some_and(|k| k != &record.mediatype)
                {
                    continue;
                }
                let query = TermQuery::new(
                    Term::from_field_text(q.fields().id, id),
                    IndexRecordOption::Basic,
                );
                let addresses = q
                    .searcher()
                    .search(&query, &TopDocs::with_limit(2).order_by_score())?;
                if addresses.len() != 1 {
                    anyhow::bail!("library identifier document invariant");
                }
                let addr = addresses[0].1;
                let hit = q.hit(addr)?;
                if !hit.binds(&record) {
                    continue;
                }
                let bound = hit.evidence.state == "bound";
                let mut truncated = hit.evidence.creators.len() > 3;
                let creators = if bound {
                    hit.evidence
                        .creators
                        .iter()
                        .take(3)
                        .map(|v| {
                            let (s, cut) = library_format::clip(v, 128);
                            truncated |= cut;
                            s.to_owned()
                        })
                        .collect()
                } else {
                    vec![]
                };
                let year = if bound { hit.evidence.year } else { None };
                let languages = if bound {
                    hit.evidence.languages.clone()
                } else {
                    vec![]
                };
                let matched = q
                    .matched_fields(addr, &terms)?
                    .into_iter()
                    .map(|(term, mut fields)| {
                        for field in &mut fields {
                            if field == "title_plain" {
                                *field = "title".into();
                            }
                        }
                        fields.sort();
                        fields.dedup();
                        if term.len() == 4
                            && term.bytes().all(|b| b.is_ascii_digit())
                            && term.parse::<u16>().ok().is_some_and(|y| Some(y) == year)
                        {
                            fields.push("year".into());
                        }
                        Matched { term, fields }
                    })
                    .collect();
                library.context.push(Context {
                    identifier: record.identifier.clone(),
                    tier: if out.offset + (i as u64) < hits.strong_total {
                        "strong"
                    } else {
                        "weak"
                    }
                    .into(),
                    metadata: hit.evidence.state,
                    creators,
                    creators_truncated: truncated,
                    year,
                    languages,
                    matched,
                });
                out.records.push(RecordJson::from(record));
            }
            Ok(())
        });
        if exhausted {
            return Work::Budget;
        }
        if let Err(e) = hydrated {
            return Work::Index(format!("library hydration error: {e}"));
        }
        if !params.facets.is_empty() {
            match q.facets(
                &text,
                &params,
                &params.facets,
                facet_limit,
                (library.strong_total, library.weak_total),
            ) {
                Ok(f) => library.facets = Some(f),
                Err(e) => return Work::Index(format!("library facets error: {e}")),
            }
        }
        Work::Page(Box::new((out, library)))
    })
    .await;
    match result {
        Ok(Work::Page(page)) => {
            let (out, library) = *page;
            respond(&snap, out, Some(library))
        }
        Ok(Work::Stale) => unavailable(&snap, "stale"),
        Ok(Work::Budget) => {
            let empty = SearchJson {
                records: vec![],
                total: 0,
                total_is_lower_bound: false,
                offset: 0,
                limit: 0,
                counts: Default::default(),
                exact: None,
                truncated: Some("budget".into()),
                ranked: false,
                search_sequence: None,
            };
            respond(
                &snap,
                SearchJson {
                    offset: original_offset,
                    limit: original_limit,
                    ..empty
                },
                None,
            )
        }
        Ok(Work::Index(e)) => error(e),
        Err(_) => error("library task failed".into()),
    }
}
