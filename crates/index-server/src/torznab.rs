//! Torznab API (`GET /api`): caps and title search. Each item's download
//! link is the Archive `.torrent`; the magnet is the `magneturl` attribute.
//! Contract: `openspec/specs/serve-torznab/spec.md`. `q` searches answer from
//! the published ranked title index when there is one, else from the title scan.

use std::collections::HashMap;
use std::fmt::Write as _;

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use index_format::{tokenize, Record};
use tokio::sync::Semaphore;

use crate::ranked::exec::{self, Outcome};
use crate::ranked::query::Filter;
use crate::ranked::RankedReader;
use crate::state::{hex, with_chunk_budget, AppState, Snapshot};

/// Header set on a search that ran out of its chunk budget.
pub const TRUNCATED_HEADER: &str = "x-torznab-truncated";
pub const NS_TORZNAB: &str = "http://torznab.com/schemas/2015/feed";
pub const LIMIT_MAX: usize = 100;
pub const LIMIT_DEFAULT: usize = 50;

/// Upper clamp of `max_window`.
pub const MAX_WINDOW_LIMIT: usize = 100_000;

/// Default Archive announce URLs, in order.
pub const ARCHIVE_TRACKER_BT1: &str = "http://bt1.archive.org:6969/announce";
pub const ARCHIVE_TRACKER_BT2: &str = "http://bt2.archive.org:6969/announce";

/// Default webseed. A trailing slash is part of the value.
pub const ARCHIVE_WEBSEED: &str = "https://archive.org/download/";

/// The two Archive trackers, bt1 then bt2.
pub fn default_archive_trackers() -> Vec<String> {
    vec![ARCHIVE_TRACKER_BT1.into(), ARCHIVE_TRACKER_BT2.into()]
}

/// Torznab settings, a field of [`crate::Config`].
#[derive(Clone, Debug)]
pub struct TorznabConfig {
    /// Archive announce URLs on every item magnet, in order.
    /// Empty means no Archive `tr`.
    pub archive_trackers: Vec<String>,
    /// Extra announce URLs appended after [`Self::archive_trackers`].
    pub trackers: Vec<String>,
    /// Webseed (`ws`). Empty omits it. Not rewritten.
    pub webseed: String,
    /// Cap on `offset + limit`, and the scan size of a category-filtered search.
    /// Clamped to `1..=MAX_WINDOW_LIMIT` when the runtime is built.
    pub max_window: usize,
    /// Index cache misses (chunk reads) one search may cause.
    pub search_budget_chunks: u32,
    /// Searches executing on the blocking pool at once (0 is treated as 1).
    pub max_concurrent_searches: usize,
    /// Searches waiting for a permit; beyond this they get `busy`.
    pub max_queued_searches: usize,
}

impl Default for TorznabConfig {
    fn default() -> Self {
        let par = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        TorznabConfig {
            archive_trackers: default_archive_trackers(),
            trackers: Vec::new(),
            webseed: ARCHIVE_WEBSEED.into(),
            max_window: 1000,
            search_budget_chunks: 128,
            max_concurrent_searches: par,
            max_queued_searches: par.saturating_mul(4),
        }
    }
}

/// CLI flags, flattened into `cli::ServeArgs`.
#[derive(clap::Args, Debug, Clone)]
pub struct TorznabArgs {
    /// Archive announce URL on item magnets (repeatable).
    /// Replaces the defaults (bt1 then bt2 at archive.org:6969).
    /// Empty values are dropped, so one empty value clears the list.
    #[arg(
        long = "torznab-archive-tracker",
        num_args = 1,
        action = clap::ArgAction::Append
    )]
    pub archive_trackers: Option<Vec<String>>,
    /// Extra tracker URL appended after the Archive list (repeatable).
    #[arg(long = "torznab-tracker")]
    pub trackers: Vec<String>,
    /// Webseed (`ws`) on item magnets.
    /// Default is the Archive download prefix, with a trailing slash.
    /// An empty value omits `ws`. Any other value is used as given,
    /// including one without a trailing slash.
    #[arg(long = "torznab-webseed", default_value = ARCHIVE_WEBSEED)]
    pub webseed: String,
    #[arg(long, default_value_t = TorznabConfig::default().max_window)]
    pub torznab_max_window: usize,
    #[arg(long, default_value_t = TorznabConfig::default().search_budget_chunks)]
    pub torznab_search_budget_chunks: u32,
    /// Default: available parallelism. At least 1.
    #[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
    pub torznab_max_concurrent_searches: Option<u64>,
    /// Default: 4 × concurrency.
    #[arg(long)]
    pub torznab_max_queued_searches: Option<usize>,
}

impl TorznabArgs {
    pub fn to_config(&self) -> TorznabConfig {
        let d = TorznabConfig::default();
        let conc = self
            .torznab_max_concurrent_searches
            .map(|n| usize::try_from(n).unwrap_or(usize::MAX))
            .unwrap_or(d.max_concurrent_searches);
        TorznabConfig {
            archive_trackers: match &self.archive_trackers {
                None => default_archive_trackers(),
                Some(v) => trimmed_nonempty(v),
            },
            trackers: trimmed_nonempty(&self.trackers),
            webseed: self.webseed.trim().to_string(),
            max_window: self.torznab_max_window,
            search_budget_chunks: self.torznab_search_budget_chunks,
            max_concurrent_searches: conc,
            max_queued_searches: self
                .torznab_max_queued_searches
                .unwrap_or(conc.saturating_mul(4)),
        }
    }
}

/// Per-server Torznab state held in `AppState`.
pub struct Runtime {
    pub cfg: TorznabConfig,
    sem: Arc<Semaphore>,
    waiting: AtomicUsize,
    running: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
}

impl Runtime {
    pub fn new(mut cfg: TorznabConfig) -> Self {
        cfg.max_concurrent_searches = cfg.max_concurrent_searches.clamp(1, Semaphore::MAX_PERMITS);
        // Keeps `max_window + 1` exact: the lookahead never saturates onto a real candidate.
        cfg.max_window = cfg.max_window.clamp(1, MAX_WINDOW_LIMIT);
        let sem = Arc::new(Semaphore::new(cfg.max_concurrent_searches));
        Runtime {
            cfg,
            sem,
            waiting: AtomicUsize::new(0),
            running: Arc::default(),
            peak: Arc::default(),
        }
    }

    /// Searches executing index work now.
    pub fn running(&self) -> usize {
        self.running.load(Ordering::SeqCst)
    }

    /// Highest number of searches ever executing at once.
    pub fn peak_running(&self) -> usize {
        self.peak.load(Ordering::SeqCst)
    }
}

/// Test hook: extra milliseconds each search's blocking work sleeps while it
/// holds its permit (0 in production).
#[doc(hidden)]
pub static TEST_SEARCH_DELAY_MS: AtomicU64 = AtomicU64::new(0);

/// Max distinct query tokens.
pub const MAX_TOKENS: usize = 16;

pub fn routes() -> Router<AppState> {
    Router::new().route("/api", get(api))
}

// ---------------------------------------------------------------- categories

pub const CATEGORIES: [(u32, &str); 6] = [
    (2000, "Movies"),
    (3000, "Audio"),
    (4000, "PC"),
    (5000, "TV"),
    (7000, "Books"),
    (8000, "Other"),
];

/// Collections whose `movies` items are also TV.
pub const TV_COLLECTIONS: [&str; 4] = ["tvarchive", "television", "tvnews", "classic_tv"];

/// Mediatypes with a family of their own (a `cat` id divided by 1000). Every
/// other mediatype is Other (8000); `movies` in a [`TV_COLLECTIONS`]
/// collection is also TV (5000). This table drives both [`categories`] and
/// the ranked index's category filter (`ranked::query::Filter::Categories`).
pub const MEDIATYPE_FAMILIES: [(&str, u32); 5] = [
    ("movies", 2),
    ("audio", 3),
    ("etree", 3),
    ("software", 4),
    ("texts", 7),
];

/// Newznab categories of a record (design table).
pub fn categories(r: &Record) -> Vec<u32> {
    let Some(&(_, fam)) = MEDIATYPE_FAMILIES.iter().find(|(m, _)| *m == r.mediatype) else {
        return vec![8000];
    };
    let mut out = vec![fam * 1000];
    if r.mediatype == "movies"
        && r.collections
            .iter()
            .any(|c| TV_COLLECTIONS.contains(&c.as_str()))
    {
        out.push(5000);
    }
    out
}

/// Family match: same thousand. An empty request matches everything.
pub fn cat_matches(requested: &[u32], item: &[u32]) -> bool {
    requested.is_empty()
        || requested
            .iter()
            .any(|c| item.iter().any(|k| c / 1000 == k / 1000))
}

/// Caps element, `t=` value, and the category family a typed search restricts
/// to. `None` is a general search. Caps and dispatch both come from this
/// table, so an advertised function cannot drift from an accepted one.
pub const SEARCH_FUNCTIONS: &[(&str, &str, Option<u32>)] = &[
    ("search", "search", None),
    ("tv-search", "tvsearch", Some(5000)),
    ("movie-search", "movie", Some(2000)),
    ("music-search", "music", Some(3000)),
    ("audio-search", "audio", Some(3000)),
    ("book-search", "book", Some(7000)),
];

/// `Some` when `t` is advertised. The inner value is that function's family.
fn search_family(t: &str) -> Option<Option<u32>> {
    SEARCH_FUNCTIONS
        .iter()
        .find(|(_, name, _)| *name == t)
        .map(|(_, _, family)| *family)
}

/// The category list a search actually uses.
///
/// A general search keeps the client's list, and an empty list matches every
/// category. A typed search with no `cat` uses its family. A typed search
/// keeps only the requested ids in its family. `None` means that intersection
/// is empty: that must not be passed on, because an empty list matches all.
fn effective_cats(family: Option<u32>, cats: Vec<u32>) -> Option<Vec<u32>> {
    let Some(fam) = family else {
        return Some(cats);
    };
    if cats.is_empty() {
        return Some(vec![fam]);
    }
    let kept: Vec<u32> = cats
        .into_iter()
        .filter(|c| c / 1000 == fam / 1000)
        .collect();
    if kept.is_empty() {
        None
    } else {
        Some(kept)
    }
}

// ---------------------------------------------------------------- text helpers

/// XML-escape, dropping characters XML 1.0 does not allow.
pub fn xml_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            '\t' | '\n' | '\r' => o.push(c),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
            c => o.push(c),
        }
    }
    o
}

/// Percent-encode all but RFC 3986 unreserved characters.
pub fn pct(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            o.push(b as char);
        } else {
            let _ = write!(o, "%{b:02X}");
        }
    }
    o
}

fn trimmed_nonempty(urls: &[String]) -> Vec<String> {
    urls.iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect()
}

/// `https://archive.org/download/<id>/<id>_archive.torrent`, identifier percent-encoded.
pub fn archive_torrent_url(identifier: &str) -> String {
    let id = pct(identifier);
    format!("https://archive.org/download/{id}/{id}_archive.torrent")
}

/// Item magnet: `xt`, `dn`, Archive `tr`, extra `tr`, `ws` when set, `xs`.
pub fn magnet(r: &Record, cfg: &TorznabConfig) -> String {
    let mut m = format!(
        "magnet:?xt=urn:btih:{}&dn={}",
        hex(&r.infohash),
        pct(display_title(r))
    );
    for t in cfg.archive_trackers.iter().chain(cfg.trackers.iter()) {
        m.push_str("&tr=");
        m.push_str(&pct(t));
    }
    if !cfg.webseed.is_empty() {
        m.push_str("&ws=");
        m.push_str(&pct(&cfg.webseed));
    }
    m.push_str("&xs=");
    m.push_str(&pct(&archive_torrent_url(&r.identifier)));
    m
}

fn display_title(r: &Record) -> &str {
    if r.title.trim().is_empty() {
        &r.identifier
    } else {
        &r.title
    }
}

/// Latest instant formatted: 9999-12-31T23:59:59Z.
pub const MAX_UNIX: u64 = 253_402_300_799;

/// RFC 2822 date in GMT for a unix time (clamped to [`MAX_UNIX`]).
pub fn rfc2822(unix: u64) -> String {
    let unix = unix.min(MAX_UNIX);
    let days = (unix / 86400) as i64;
    let secs = unix % 86400;
    // Civil from days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    const WD: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MO: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!(
        "{}, {:02} {} {} {:02}:{:02}:{:02} GMT",
        WD[days.rem_euclid(7) as usize],
        d,
        MO[(m - 1) as usize],
        y,
        secs / 3600,
        (secs / 60) % 60,
        secs % 60
    )
}

// ---------------------------------------------------------------- responses

fn xml(body: String, ctype: &'static str) -> Response {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, HeaderValue::from_static(ctype))],
        body,
    )
        .into_response()
}

/// Torznab error document (HTTP 200, Newznab convention).
pub fn error(code: u16, description: &str) -> Response {
    xml(
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<error code=\"{code}\" description=\"{}\"/>\n",
            xml_escape(description)
        ),
        "application/xml; charset=utf-8",
    )
}

pub fn caps_xml() -> String {
    let mut s = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<caps>\n  <server version=\"1.0\" title=\"index-server\" strapline=\"Internet Archive torrent index\"/>\n",
    );
    let _ = writeln!(
        s,
        "  <limits max=\"{LIMIT_MAX}\" default=\"{LIMIT_DEFAULT}\"/>"
    );
    s.push_str("  <searching>\n");
    for (element, _, _) in SEARCH_FUNCTIONS {
        let _ = writeln!(
            s,
            "    <{element} available=\"yes\" supportedParams=\"q\"/>"
        );
    }
    s.push_str("  </searching>\n  <categories>\n");
    for (id, name) in CATEGORIES {
        let _ = writeln!(s, "    <category id=\"{id}\" name=\"{name}\"/>");
    }
    s.push_str("  </categories>\n</caps>\n");
    s
}

/// RSS feed of `items` (already windowed).
pub fn feed_xml(
    items: &[Record],
    offset: usize,
    total: usize,
    pub_date: &str,
    cfg: &TorznabConfig,
    edition_order: bool,
) -> String {
    let mut description = String::from(
        "Internet Archive torrent index. pubDate is the index snapshot time, not the item upload date; seeders and peers are unknown and omitted.",
    );
    if edition_order {
        description.push_str(" Order is by catalogue edition, not upload date.");
    }
    let mut s = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rss version=\"2.0\" xmlns:atom=\"http://www.w3.org/2005/Atom\" xmlns:torznab=\"{NS_TORZNAB}\">\n<channel>\n  <title>index-server</title>\n  <link>https://archive.org/</link>\n  <description>{description}</description>\n  <torznab:response offset=\"{offset}\" total=\"{total}\"/>\n"
    );
    for r in items {
        let title = xml_escape(display_title(r));
        let id = xml_escape(&r.identifier);
        let page = format!(
            "https://archive.org/details/{}",
            xml_escape(&pct(&r.identifier))
        );
        let torrent = xml_escape(&archive_torrent_url(&r.identifier));
        let mag = xml_escape(&magnet(r, cfg));
        let cats = categories(r);
        let _ = write!(
            s,
            "  <item>\n    <title>{title}</title>\n    <guid isPermaLink=\"true\">{page}</guid>\n    <comments>{page}</comments>\n    <link>{torrent}</link>\n    <pubDate>{pub_date}</pubDate>\n    <size>{size}</size>\n    <description>Internet Archive item {id}; mediatype {mt}; collections {cols}</description>\n",
            size = r.size,
            mt = xml_escape(&r.mediatype),
            cols = xml_escape(&r.collections.join(",")),
        );
        for c in &cats {
            let _ = writeln!(s, "    <category>{c}</category>");
        }
        let _ = writeln!(
            s,
            "    <enclosure url=\"{torrent}\" length=\"{}\" type=\"application/x-bittorrent\"/>",
            r.size
        );
        for c in &cats {
            let _ = writeln!(s, "    <torznab:attr name=\"category\" value=\"{c}\"/>");
        }
        let _ = write!(
            s,
            "    <torznab:attr name=\"size\" value=\"{}\"/>\n    <torznab:attr name=\"infohash\" value=\"{}\"/>\n    <torznab:attr name=\"magneturl\" value=\"{mag}\"/>\n    <torznab:attr name=\"downloadvolumefactor\" value=\"0\"/>\n    <torznab:attr name=\"uploadvolumefactor\" value=\"1\"/>\n  </item>\n",
            r.size,
            hex(&r.infohash)
        );
    }
    s.push_str("</channel>\n</rss>\n");
    s
}

const RSS: &str = "application/rss+xml; charset=utf-8";

// ---------------------------------------------------------------- handler

fn param_u64(p: &HashMap<String, String>, k: &str, default: u64) -> Result<u64, Response> {
    match p.get(k).map(|v| v.trim()) {
        None | Some("") => Ok(default),
        Some(v) => v
            .parse()
            .map_err(|_| error(201, &format!("Incorrect parameter ({k})"))),
    }
}

fn param_cats(p: &HashMap<String, String>) -> Result<Vec<u32>, Response> {
    match p.get("cat").map(|v| v.trim()) {
        None | Some("") => Ok(Vec::new()),
        Some(v) => v
            .split(',')
            .filter(|c| !c.trim().is_empty())
            .map(|c| {
                c.trim()
                    .parse::<u32>()
                    .map_err(|_| error(201, "Incorrect parameter (cat)"))
            })
            .collect(),
    }
}

async fn api(State(st): State<AppState>, Query(p): Query<HashMap<String, String>>) -> Response {
    match p.get("t").map(String::as_str) {
        None | Some("") => error(200, "Missing parameter (t)"),
        Some("caps") => xml(caps_xml(), "application/xml; charset=utf-8"),
        Some(t) if search_family(t).is_some() => search(st, p).await,
        Some(_) => error(202, "No such function"),
    }
}

fn truncated(mut r: Response, why: &'static str) -> Response {
    r.headers_mut()
        .insert(TRUNCATED_HEADER, HeaderValue::from_static(why));
    r
}

/// Decrements the waiting count when the waiter leaves (permit or cancel).
struct Waiting<'a>(&'a AtomicUsize);

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Tracks the executing count inside the blocking closure.
struct Running(Arc<AtomicUsize>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// An admitted search: holds its owned permit until [`Admission::enter`]'s
/// guard drops, inside the blocking closure that does the search's work.
pub(crate) struct Admission {
    permit: tokio::sync::OwnedSemaphorePermit,
    running: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
}

/// Guard of a running search: permit plus the running count.
pub(crate) struct Entered {
    _running: Running,
    _permit: tokio::sync::OwnedSemaphorePermit,
}

impl Admission {
    /// Call first thing in the blocking closure; drop at its end.
    pub(crate) fn enter(self) -> Entered {
        let now = self.running.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(now, Ordering::SeqCst);
        Entered {
            _running: Running(self.running),
            _permit: self.permit,
        }
    }
}

impl Runtime {
    /// Admission shared by Torznab, the JSON scan and ranked search: a bounded
    /// queue, then one owned permit per executing search.
    pub(crate) async fn admit(&self) -> Result<Admission, ScanFail> {
        if self.waiting.fetch_add(1, Ordering::SeqCst) >= self.cfg.max_queued_searches
            && self.sem.available_permits() == 0
        {
            self.waiting.fetch_sub(1, Ordering::SeqCst);
            return Err(ScanFail::Busy);
        }
        let permit = {
            let _w = Waiting(&self.waiting);
            match self.sem.clone().acquire_owned().await {
                Ok(p) => p,
                Err(_) => return Err(ScanFail::ShuttingDown),
            }
        };
        Ok(Admission {
            permit,
            running: self.running.clone(),
            peak: self.peak.clone(),
        })
    }

    /// Searches waiting for a permit now.
    pub fn waiting(&self) -> usize {
        self.waiting.load(Ordering::SeqCst)
    }

    /// Test hook: take one search permit and hold it until the guard drops.
    #[doc(hidden)]
    pub async fn test_hold_permit(&self) -> tokio::sync::OwnedSemaphorePermit {
        self.sem
            .clone()
            .acquire_owned()
            .await
            .expect("semaphore open")
    }
}

/// Why a title scan returned nothing.
#[derive(Debug)]
pub(crate) enum ScanFail {
    /// The admission queue was full.
    Busy,
    /// The scan spent its chunk budget.
    Budget,
    ShuttingDown,
    Index(String),
    Task,
}

/// Title scan shared by Torznab and `/v1/search`: bounded queue, one permit
/// per running search, the chunk budget, and a one-record lookahead.
/// Returns at most `n - 1` records and whether the scan finished (`true`:
/// every match is in the list, so the total is exact).
pub(crate) async fn scan_titles(
    st: &AppState,
    snap: Arc<Snapshot>,
    q: String,
    n: usize,
) -> Result<(Vec<Record>, bool), ScanFail> {
    let rt = st.torznab();
    let admission = rt.admit().await?;
    let budget = rt.cfg.search_budget_chunks;
    let res = tokio::task::spawn_blocking(move || {
        let _entered = admission.enter(); // permit released only when this closure ends
        let delay = TEST_SEARCH_DELAY_MS.load(Ordering::Relaxed);
        if delay > 0 {
            std::thread::sleep(std::time::Duration::from_millis(delay));
        }
        with_chunk_budget(budget, || snap.index().search_title(&q, n))
    })
    .await;
    let mut recs = match res {
        Ok((Ok(v), _)) => v,
        Ok((Err(e), true)) => {
            tracing::warn!(error = %e, "title search over its chunk budget; returning no items");
            return Err(ScanFail::Budget);
        }
        Ok((Err(e), false)) => {
            tracing::error!(error = %e, "title search failed");
            return Err(ScanFail::Index(e.to_string()));
        }
        Err(_) => return Err(ScanFail::Task),
    };
    // Fewer than `n` records: the scan finished and every record is kept (exact
    // total). Exactly `n`: the last one is only a lookahead, dropped here.
    let complete = recs.len() < n;
    recs.truncate(n - 1);
    Ok((recs, complete))
}

/// Map an edition-ordered read onto a feed. Every response on this path,
/// including zero-item `depth`, `busy` and `budget`, carries the edition
/// sentence. The caller has already refused an empty category intersection.
async fn edition_feed(
    st: &AppState,
    snap: Arc<Snapshot>,
    reader: Arc<RankedReader>,
    filter: Filter,
    offset: usize,
    limit: usize,
    feed: &impl Fn(&[Record], usize, bool) -> Response,
) -> Response {
    match exec::execute_by_edition(st, snap, reader, filter, offset as u64, limit as u64).await {
        Outcome::Page { hits, records } => {
            let total = usize::try_from(hits.total).unwrap_or(usize::MAX);
            let r = feed(&records, total, true);
            if hits.too_deep {
                truncated(r, "depth")
            } else {
                r
            }
        }
        Outcome::Busy => truncated(feed(&[], 0, true), "busy"),
        Outcome::Budget => {
            tracing::warn!(
                "edition-ordered Torznab feed over its chunk budget; returning no items"
            );
            truncated(feed(&[], 0, true), "budget")
        }
        Outcome::ShuttingDown => error(900, "server shutting down"),
        Outcome::Index(e) => {
            tracing::error!(error = %e, "edition-ordered Torznab feed failed");
            error(900, &e)
        }
        Outcome::Task => error(900, "search task failed"),
    }
}

async fn search(st: AppState, p: HashMap<String, String>) -> Response {
    let family = match p.get("t").map(String::as_str).and_then(search_family) {
        Some(f) => f,
        None => return error(202, "No such function"),
    };
    let rt = st.torznab();
    let cats = match param_cats(&p) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let offset = match param_u64(&p, "offset", 0) {
        Ok(v) => usize::try_from(v).unwrap_or(usize::MAX),
        Err(e) => return e,
    };
    let limit = match param_u64(&p, "limit", LIMIT_DEFAULT as u64) {
        Ok(v) => (v.min(LIMIT_MAX as u64)) as usize,
        Err(e) => return e,
    };
    let q = p.get("q").cloned().unwrap_or_default();
    let tokens = tokenize(&q).len();
    if tokens > MAX_TOKENS {
        return error(
            201,
            &format!("Incorrect parameter (q has more than {MAX_TOKENS} terms)"),
        );
    }
    // One edition (snapshot, and the ranked reader if one is published) for
    // records and pubDate alike.
    let ed = st.edition();
    let snap = ed.snapshot.clone();
    let pub_date = rfc2822(snap.manifest().created_unix);
    // Item magnets use the Torznab lists only. Announce URLs stay on the
    // catalogue torrent; they are not copied here, and none is invented
    // from the bind address.
    let cfg = st.torznab().cfg.clone();
    let feed = |items: &[Record], total: usize, edition_order: bool| {
        xml(
            feed_xml(items, offset, total, &pub_date, &cfg, edition_order),
            RSS,
        )
    };
    let empty = |total: usize| feed(&[], total, false);
    // An empty intersection is not an empty list: an empty list matches all.
    // This gate is before any read, including the edition feed.
    let cats = match effective_cats(family, cats) {
        Some(c) => c,
        None => return empty(0),
    };
    if tokens == 0 {
        let Some(reader) = ed.ranked.clone() else {
            return empty(0);
        };
        return edition_feed(
            &st,
            snap,
            reader,
            Filter::Categories(cats),
            offset,
            limit,
            &feed,
        )
        .await;
    }
    if let Some(reader) = ed.ranked.clone() {
        let req = exec::Request {
            q,
            filter: Filter::Categories(cats),
            counts: false,
            offset: offset as u64,
            limit: limit as u64,
        };
        return match exec::execute(&st, snap, reader, req).await {
            Outcome::Page { hits, records } => {
                let total = usize::try_from(hits.total).unwrap_or(usize::MAX);
                let r = feed(&records, total, false);
                if hits.too_deep {
                    truncated(r, "depth")
                } else {
                    r
                }
            }
            Outcome::Busy => truncated(empty(0), "busy"),
            Outcome::Budget => {
                tracing::warn!("ranked Torznab search over its chunk budget; returning no items");
                truncated(empty(0), "budget")
            }
            Outcome::ShuttingDown => error(900, "server shutting down"),
            Outcome::Index(e) => {
                tracing::error!(error = %e, "ranked Torznab search failed");
                error(900, &e)
            }
            Outcome::Task => error(900, "search task failed"),
        };
    }
    // The title scan (no published ranked index, or indexing off).
    let window = rt.cfg.max_window;
    if limit == 0 {
        return empty(0);
    }
    if offset >= window {
        return truncated(empty(0), "window");
    }
    let end = offset.saturating_add(limit).min(window);
    // The last of `n` records is a lookahead; window <= MAX_WINDOW_LIMIT so +1 is exact.
    let n = if cats.is_empty() { end } else { window }
        .checked_add(1)
        .expect("max_window is clamped");

    let (recs, complete) = match scan_titles(&st, snap.clone(), q, n).await {
        Ok(v) => v,
        Err(ScanFail::Busy) => return truncated(empty(0), "busy"),
        Err(ScanFail::Budget) => return truncated(empty(0), "budget"),
        Err(ScanFail::ShuttingDown) => return error(900, "server shutting down"),
        Err(ScanFail::Index(e)) => return error(900, &format!("index error: {e}")),
        Err(ScanFail::Task) => return error(900, "search task failed"),
    };
    let matched: Vec<Record> = recs
        .into_iter()
        .filter(|r| cat_matches(&cats, &categories(r)))
        .collect();
    // Without `cat` the lookahead is a further match, so the lower bound counts it.
    let total = matched.len() + usize::from(!complete && cats.is_empty());
    let page_end = end.min(total);
    let page = if offset < page_end {
        &matched[offset..page_end]
    } else {
        &[][..]
    };
    let r = feed(page, total, false);
    if complete {
        r
    } else {
        truncated(r, "window")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(rfc2822(0), "Thu, 01 Jan 1970 00:00:00 GMT");
        assert_eq!(rfc2822(1_700_000_000), "Tue, 14 Nov 2023 22:13:20 GMT");
        assert_eq!(rfc2822(951_782_400), "Tue, 29 Feb 2000 00:00:00 GMT");
        assert_eq!(rfc2822(u64::MAX), "Fri, 31 Dec 9999 23:59:59 GMT");
    }

    #[test]
    fn escaping_and_pct() {
        assert_eq!(xml_escape("a&<>\"'\u{1}b"), "a&amp;&lt;&gt;&quot;&apos;b");
        assert_eq!(pct("a b/é"), "a%20b%2F%C3%A9");
    }

    #[test]
    fn families() {
        assert!(cat_matches(&[5030, 5040], &[2000, 5000]));
        assert!(!cat_matches(&[3010], &[2000]));
        assert!(cat_matches(&[], &[8000]));
    }

    #[test]
    fn category_table() {
        let r = |m: &str, c: &[&str]| Record {
            identifier: "x".into(),
            infohash: [0; 20],
            title: String::new(),
            size: 0,
            mediatype: m.into(),
            collections: c.iter().map(|s| s.to_string()).collect(),
        };
        assert_eq!(categories(&r("movies", &[])), [2000]);
        assert_eq!(categories(&r("movies", &["a", "tvnews"])), [2000, 5000]);
        assert_eq!(categories(&r("texts", &["tvnews"])), [7000]);
        assert_eq!(categories(&r("audio", &[])), [3000]);
        assert_eq!(categories(&r("etree", &[])), [3000]);
        assert_eq!(categories(&r("software", &[])), [4000]);
        assert_eq!(categories(&r("", &[])), [8000]);
        assert_eq!(categories(&r("Movies", &["tvnews"])), [8000]);
    }

    #[test]
    fn advertised_functions_are_the_dispatch_table() {
        let xml = caps_xml();
        for (element, t, family) in SEARCH_FUNCTIONS {
            assert!(
                xml.contains(&format!(
                    "<{element} available=\"yes\" supportedParams=\"q\"/>"
                )),
                "{element}"
            );
            assert_eq!(search_family(t), Some(*family));
        }
        assert_eq!(search_family("nope"), None);
        assert_eq!(effective_cats(None, vec![]), Some(vec![]));
        assert_eq!(
            effective_cats(Some(3000), vec![2000, 3010]),
            Some(vec![3010])
        );
        assert_eq!(effective_cats(Some(3000), vec![]), Some(vec![3000]));
        assert_eq!(effective_cats(Some(3000), vec![2000]), None);
        assert_eq!(
            effective_cats(Some(5000), vec![5030, 3010]),
            Some(vec![5030])
        );
    }
}

#[cfg(test)]
mod config_tests {
    use super::*;

    #[test]
    fn extreme_config_values_are_clamped() {
        let rt = Runtime::new(TorznabConfig {
            max_window: usize::MAX,
            max_concurrent_searches: 0,
            ..TorznabConfig::default()
        });
        assert_eq!(rt.cfg.max_window, MAX_WINDOW_LIMIT);
        assert_eq!(rt.cfg.max_concurrent_searches, 1);
        let args = TorznabArgs {
            archive_trackers: None,
            trackers: vec![],
            webseed: ARCHIVE_WEBSEED.into(),
            torznab_max_window: 0,
            torznab_search_budget_chunks: 1,
            torznab_max_concurrent_searches: Some(u64::MAX),
            torznab_max_queued_searches: None,
        };
        let c = args.to_config();
        assert_eq!(c.max_queued_searches, usize::MAX);
        assert_eq!(Runtime::new(c).cfg.max_window, 1);
    }
}

#[cfg(test)]
mod link_tests {
    use super::*;
    use clap::Parser;

    fn rec(id: &str) -> Record {
        Record {
            identifier: id.into(),
            infohash: [0xab; 20],
            title: "Title".into(),
            size: 9,
            mediatype: "texts".into(),
            collections: vec![],
        }
    }

    #[test]
    fn default_magnet_order_and_torrent_url() {
        let url = archive_torrent_url("gd77");
        assert_eq!(
            url,
            "https://archive.org/download/gd77/gd77_archive.torrent"
        );
        let m = magnet(&rec("gd77"), &TorznabConfig::default());
        assert_eq!(
            m,
            format!(
                "magnet:?xt=urn:btih:{}&dn=Title&tr={}&tr={}&ws={}&xs={}",
                "ab".repeat(20),
                pct(ARCHIVE_TRACKER_BT1),
                pct(ARCHIVE_TRACKER_BT2),
                pct(ARCHIVE_WEBSEED),
                pct(&url),
            )
        );
    }

    #[test]
    fn extra_trackers_follow_archive_and_clear_drops_tr_and_ws() {
        let cfg = TorznabConfig {
            trackers: vec!["udp://t.example/a?b=c&d".into()],
            ..TorznabConfig::default()
        };
        let m = magnet(&rec("gd77"), &cfg);
        let archive = format!(
            "&tr={}&tr={}",
            pct(ARCHIVE_TRACKER_BT1),
            pct(ARCHIVE_TRACKER_BT2)
        );
        let extra = format!("&tr={}", pct("udp://t.example/a?b=c&d"));
        let pos_archive = m.find(&archive).expect(&m);
        let pos_extra = m.find(&extra).expect(&m);
        assert!(pos_extra > pos_archive, "{m}");
        assert!(m.find("&ws=").expect(&m) > pos_extra, "{m}");

        let cleared = TorznabConfig {
            archive_trackers: Vec::new(),
            trackers: Vec::new(),
            webseed: String::new(),
            ..TorznabConfig::default()
        };
        let m = magnet(&rec("gd77"), &cleared);
        assert!(!m.contains("&tr="), "{m}");
        assert!(!m.contains("&ws="), "{m}");
        assert!(m.contains("&xs="), "{m}");
        assert!(m.starts_with("magnet:?xt=urn:btih:"), "{m}");
    }

    #[test]
    fn identifier_is_encoded_twice_in_xs() {
        let id = "a b&c";
        let url = archive_torrent_url(id);
        assert_eq!(
            url,
            "https://archive.org/download/a%20b%26c/a%20b%26c_archive.torrent"
        );
        // `.` and `..` are unreserved, so they stay and a URL parser may normalise them.
        assert_eq!(
            archive_torrent_url(".."),
            "https://archive.org/download/../.._archive.torrent"
        );
        let m = magnet(&rec(id), &TorznabConfig::default());
        assert!(m.contains(&format!("&xs={}", pct(&url))), "{m}");
        assert!(m.contains("a%2520b%2526c"), "{m}");
        let xml = feed_xml(
            &[rec(id)],
            0,
            1,
            "Thu, 01 Jan 1970 00:00:00 GMT",
            &TorznabConfig::default(),
            false,
        );
        assert!(xml.contains(&format!("<link>{url}</link>")), "{xml}");
        assert!(xml.contains(&format!("enclosure url=\"{url}\"")), "{xml}");
        assert!(xml.contains("&amp;xs="), "{xml}");
    }

    #[test]
    fn flags_replace_or_empty() {
        #[derive(Parser)]
        struct Probe {
            #[command(flatten)]
            t: TorznabArgs,
        }
        let defaults = Probe::try_parse_from(["p"]).unwrap().t.to_config();
        assert_eq!(defaults.archive_trackers, default_archive_trackers());
        assert_eq!(defaults.webseed, ARCHIVE_WEBSEED);
        assert!(defaults.trackers.is_empty());

        let cleared = Probe::try_parse_from([
            "p",
            "--torznab-archive-tracker",
            "",
            "--torznab-webseed",
            "  ",
        ])
        .unwrap()
        .t
        .to_config();
        assert!(cleared.archive_trackers.is_empty());
        assert!(cleared.webseed.is_empty());

        let replaced = Probe::try_parse_from([
            "p",
            "--torznab-archive-tracker",
            "http://a.example/announce",
            "--torznab-archive-tracker",
            "  ",
            "--torznab-archive-tracker",
            "http://b.example/announce",
            "--torznab-tracker",
            "http://extra.example/announce",
            "--torznab-webseed",
            "https://mirror.example/d",
        ])
        .unwrap()
        .t
        .to_config();
        assert_eq!(
            replaced.archive_trackers,
            vec![
                "http://a.example/announce".to_string(),
                "http://b.example/announce".to_string()
            ]
        );
        assert_eq!(
            replaced.trackers,
            vec!["http://extra.example/announce".to_string()]
        );
        assert_eq!(replaced.webseed, "https://mirror.example/d");
    }
}
