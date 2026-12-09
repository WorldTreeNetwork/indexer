//! Ranked title index: an embedded Tantivy index derived from the served
//! manifest, built and caught up in the background, answering `/v1/search`.
//! Contract: `openspec/specs/serve-http/spec.md`; decisions 1-12 in
//! `openspec/changes/archive/2026-12-08-add-ranked-title-search/design.md`.
//! Nothing here writes a pack or the manifest; the search directory
//! is derived state and deleting it only causes a rebuild.

pub mod entries;
pub(crate) mod exec;
mod indexer;
pub mod query;
pub mod schema;
pub mod store;

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use anyhow::Result;
use tantivy::query::AllQuery;
use tantivy::{ReloadPolicy, Searcher};
use tokio::sync::watch;

use crate::state::Snapshot;
pub use indexer::spawn;
use schema::Fields;
use store::{Generation, Payload};

/// Default bound on `offset + limit` for ranked pages.
pub const DEFAULT_MAX_DEPTH: u64 = 10_000;
pub const DEFAULT_WRITER_HEAP_MB: usize = 320;
pub const DEFAULT_INDEX_THREADS: usize = 4;
pub const DEFAULT_SEARCH_THREADS: usize = 4;

/// Points in the indexer and the ranked request path where a test hook runs
/// (on the blocking thread doing the work; a hook may block to stage a race).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// After the startup scan of the search directory chose (or deleted)
    /// generations, before the first job opens, catches up or rebuilds.
    Startup,
    /// An in-place update applied segment `seq` (uncommitted), before the
    /// segment-boundary check for a newer snapshot.
    CatchUpApplied { seq: u64 },
    /// A full rebuild created generation `n` and is about to add documents.
    RebuildStarted { n: u64 },
    /// A full rebuild added every document to generation `n`, before commit.
    RebuildAdded { n: u64 },
    /// Tantivy committed generation `n`; the directory sync comes next.
    Committed { n: u64 },
    /// A reader for `sequence` is warm and about to be published.
    BeforePublish { sequence: u64 },
    /// A ranked request scored its page and is about to hydrate it.
    Hydrating,
}

/// Test hook, called at every [`Stage`].
#[derive(Clone)]
pub struct TestHook(pub Arc<dyn Fn(Stage) + Send + Sync>);

impl fmt::Debug for TestHook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TestHook")
    }
}

/// Ranked search settings, a field of [`crate::Config`].
#[derive(Clone, Debug)]
pub struct SearchConfig {
    /// `--search on|off`. Off: no indexer, the search directory is neither
    /// created nor read, and `/v1/search` always scans.
    pub enabled: bool,
    /// Search directory; `None` is `<data>/search`.
    pub dir: Option<PathBuf>,
    /// Tantivy search executor threads per index (scoring and aggregation only).
    pub search_threads: usize,
    /// Tantivy indexing threads.
    pub index_threads: usize,
    /// Tantivy writer heap, bytes (raised to Tantivy's per-thread minimum).
    pub writer_heap_bytes: usize,
    /// Bound on `offset + limit` for ranked pages.
    pub max_depth: u64,
    #[doc(hidden)]
    pub test_hook: Option<TestHook>,
}

impl Default for SearchConfig {
    fn default() -> Self {
        SearchConfig {
            enabled: true,
            dir: None,
            search_threads: DEFAULT_SEARCH_THREADS,
            index_threads: DEFAULT_INDEX_THREADS,
            writer_heap_bytes: DEFAULT_WRITER_HEAP_MB * 1_000_000,
            max_depth: DEFAULT_MAX_DEPTH,
            test_hook: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum OnOff {
    On,
    Off,
}

/// CLI flags, flattened into `cli::ServeArgs`.
#[derive(clap::Args, Debug, Clone)]
pub struct SearchArgs {
    /// Ranked title index for /v1/search (off: title scan only, no search directory).
    #[arg(long = "search", value_enum, default_value = "on")]
    pub search: OnOff,
    /// Search directory (default: <data>/search). Derived state; safe to delete.
    #[arg(long)]
    pub search_dir: Option<PathBuf>,
    /// Tantivy search threads per query.
    #[arg(long, default_value_t = DEFAULT_SEARCH_THREADS)]
    pub search_threads: usize,
    /// Tantivy indexing threads.
    #[arg(long, default_value_t = DEFAULT_INDEX_THREADS)]
    pub search_index_threads: usize,
    /// Tantivy writer heap in MB.
    #[arg(long, default_value_t = DEFAULT_WRITER_HEAP_MB)]
    pub search_writer_heap: usize,
    /// Largest offset + limit a ranked page may reach.
    #[arg(long, default_value_t = DEFAULT_MAX_DEPTH)]
    pub search_max_depth: u64,
}

impl SearchArgs {
    pub fn to_config(&self) -> SearchConfig {
        SearchConfig {
            enabled: self.search == OnOff::On,
            dir: self.search_dir.clone(),
            search_threads: self.search_threads,
            index_threads: self.search_index_threads,
            writer_heap_bytes: self.search_writer_heap.saturating_mul(1_000_000),
            max_depth: self.search_max_depth,
            test_hook: None,
        }
    }
}

/// Indexer job counters (observability and tests).
#[derive(Debug, Default)]
pub struct Stats {
    /// A paired generation opened and published without changes.
    pub opens: AtomicU64,
    /// In-place append catch-ups committed.
    pub catchups: AtomicU64,
    /// Full rebuilds committed.
    pub rebuilds: AtomicU64,
    /// Uncommitted in-place updates discarded (superseded or stopped).
    pub rollbacks: AtomicU64,
    /// Rebuilds abandoned: for a newer non-append snapshot (at most once
    /// between published rebuilds, decision 12) or at shutdown.
    pub abandoned: AtomicU64,
    /// Jobs that failed.
    pub failures: AtomicU64,
}

/// Snapshot of [`Stats`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StatsView {
    pub opens: u64,
    pub catchups: u64,
    pub rebuilds: u64,
    pub rollbacks: u64,
    pub abandoned: u64,
    pub failures: u64,
}

/// Tantivy's limits: 1..=8 indexing threads, at least 15 MB of writer heap
/// per thread (and under 4 GB); at least one search thread.
fn clamp(mut cfg: SearchConfig) -> SearchConfig {
    cfg.index_threads = cfg.index_threads.clamp(1, 8);
    cfg.search_threads = cfg.search_threads.max(1);
    let min = cfg.index_threads * 15_000_000;
    cfg.writer_heap_bytes = cfg.writer_heap_bytes.clamp(min, 4_000_000_000);
    cfg
}

/// Per-server ranked-search state held in `AppState`.
pub struct Runtime {
    pub cfg: SearchConfig,
    root: PathBuf,
    /// The newest adopted snapshot, for the indexer. Sending never blocks.
    notify: watch::Sender<Arc<Snapshot>>,
    stats: Stats,
}

impl Runtime {
    pub fn new(cfg: SearchConfig, data: &Path, first: Arc<Snapshot>) -> Runtime {
        let cfg = clamp(cfg);
        let root = cfg.dir.clone().unwrap_or_else(|| data.join("search"));
        let (notify, _) = watch::channel(first);
        Runtime {
            cfg,
            root,
            notify,
            stats: Stats::default(),
        }
    }

    /// The search directory (not created when search is off).
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn enabled(&self) -> bool {
        self.cfg.enabled
    }

    pub(crate) fn adopted(&self, snap: Arc<Snapshot>) {
        self.notify.send_replace(snap);
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<Arc<Snapshot>> {
        self.notify.subscribe()
    }

    pub(crate) fn hook(&self, s: Stage) {
        if let Some(h) = &self.cfg.test_hook {
            (h.0)(s)
        }
    }

    pub(crate) fn stats_ref(&self) -> &Stats {
        &self.stats
    }

    pub fn stats(&self) -> StatsView {
        let l = |a: &AtomicU64| a.load(Ordering::SeqCst);
        StatsView {
            opens: l(&self.stats.opens),
            catchups: l(&self.stats.catchups),
            rebuilds: l(&self.stats.rebuilds),
            rollbacks: l(&self.stats.rollbacks),
            abandoned: l(&self.stats.abandoned),
            failures: l(&self.stats.failures),
        }
    }
}

/// One immutable, published index state: a Tantivy `Searcher` (manual
/// reload) over one commit, and the manifest sequence that commit reflects.
pub struct RankedReader {
    // Field order: the searcher drops before the generation it reads.
    searcher: Searcher,
    fields: Fields,
    payload: Payload,
    generation: Arc<Generation>,
}

impl RankedReader {
    /// Reader over the last commit of `g`, which must carry `payload`.
    pub(crate) fn open(g: Arc<Generation>, payload: Payload) -> Result<RankedReader> {
        let reader: tantivy::IndexReader = g
            .index()
            .reader_builder()
            .reload_policy(ReloadPolicy::Manual)
            .try_into()?;
        let searcher = reader.searcher();
        Ok(RankedReader {
            searcher,
            fields: schema::fields(g.index())?,
            payload,
            generation: g,
        })
    }

    /// Manifest sequence the ranking reflects.
    pub fn sequence(&self) -> u64 {
        self.payload.sequence
    }

    pub fn manifest_id_hex(&self) -> &str {
        &self.payload.manifest_id
    }

    pub fn generation(&self) -> &Arc<Generation> {
        &self.generation
    }

    pub fn generation_dir(&self) -> &Path {
        self.generation.dir()
    }

    pub fn num_docs(&self) -> u64 {
        self.searcher.num_docs()
    }

    /// Blocking: score (and, with `counts`, aggregate per-mediatype counts)
    /// on Tantivy's search executor.
    pub fn query(
        &self,
        q: &str,
        filter: &query::Filter,
        counts: bool,
        offset: u64,
        limit: u64,
        max_depth: u64,
    ) -> tantivy::Result<query::Ranked> {
        let terms = schema::analyze(self.generation.index(), q);
        query::run(
            &self.searcher,
            &self.fields,
            &terms,
            filter,
            counts,
            offset,
            limit,
            max_depth,
        )
    }

    /// Blocking: catalogue-edition order (`F_SEQ` descending, identifier
    /// ascending) on Tantivy's search executor. Not a title query.
    pub(crate) fn by_edition(
        &self,
        filter: &query::Filter,
        offset: u64,
        limit: u64,
        max_depth: u64,
    ) -> tantivy::Result<query::Ranked> {
        query::run_by_edition(
            &self.searcher,
            &self.fields,
            filter,
            offset,
            limit,
            max_depth,
        )
    }

    /// Fixed warm query set (decision 10): common English words, then every
    /// mediatype, so the first visitor does not pay the cold first query.
    pub(crate) fn warm(&self) -> Result<()> {
        const WORDS: [&str; 12] = [
            "the", "of", "and", "a", "live", "music", "radio", "news", "film", "book", "video", "1",
        ];
        for w in WORDS {
            self.query(w, &query::Filter::All, true, 0, 25, u64::MAX)?;
        }
        let all = self.searcher.search(&AllQuery, &query::MediaCounts)?;
        for m in all.keys() {
            let kind = query::Filter::Mediatype(schema::media_api(m).to_string());
            self.query("the", &kind, true, 0, 25, u64::MAX)?;
        }
        // The empty Torznab feed reads `F_SEQ`. Open that column here so the
        // first RSS poll is not the one that pays for it.
        self.by_edition(&query::Filter::All, 0, 25, u64::MAX)?;
        Ok(())
    }
}

/// What a request uses from start to finish: one snapshot and at most one
/// ranked reader, with `ranked.sequence() <= snapshot.sequence()`.
pub struct Edition {
    pub snapshot: Arc<Snapshot>,
    pub ranked: Option<Arc<RankedReader>>,
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use crate::cli::{Cli, Cmd};
    use crate::state::hex;

    fn serve(extra: &[&str]) -> crate::Config {
        let key = hex(&crate::testing::test_key(7).verifying_key().to_bytes());
        let mut args = vec![
            "index-server",
            "serve",
            "--data",
            "/d",
            "--publisher-key",
            &key,
        ];
        args.extend_from_slice(extra);
        match Cli::try_parse_from(args).unwrap().cmd {
            Cmd::Serve(a) => a.to_config().unwrap(),
            _ => unreachable!(),
        }
    }

    #[test]
    fn search_flags_default_on() {
        let c = serve(&[]).search;
        assert!(c.enabled);
        assert_eq!(c.dir, None);
        assert_eq!(c.search_threads, super::DEFAULT_SEARCH_THREADS);
        assert_eq!(c.index_threads, super::DEFAULT_INDEX_THREADS);
        assert_eq!(c.writer_heap_bytes, 320_000_000);
        assert_eq!(c.max_depth, 10_000);
    }

    #[test]
    fn search_flags_parse() {
        let c = serve(&[
            "--search",
            "off",
            "--search-dir",
            "/srv/search",
            "--search-threads",
            "2",
            "--search-index-threads",
            "3",
            "--search-writer-heap",
            "64",
            "--search-max-depth",
            "500",
        ])
        .search;
        assert!(!c.enabled);
        assert_eq!(c.dir.as_deref(), Some(std::path::Path::new("/srv/search")));
        assert_eq!(
            (
                c.search_threads,
                c.index_threads,
                c.writer_heap_bytes,
                c.max_depth
            ),
            (2, 3, 64_000_000, 500)
        );
        assert!(Cli::try_parse_from([
            "index-server",
            "serve",
            "--data",
            "/d",
            "--publisher-key",
            "00",
            "--search",
            "maybe"
        ])
        .is_err());
    }

    #[test]
    fn writer_settings_are_clamped() {
        let c = super::clamp(super::SearchConfig {
            index_threads: 64,
            writer_heap_bytes: 1,
            search_threads: 0,
            ..Default::default()
        });
        assert_eq!(c.index_threads, 8);
        assert_eq!(c.writer_heap_bytes, 8 * 15_000_000);
        assert_eq!(c.search_threads, 1);
    }
}
