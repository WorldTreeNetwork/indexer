//! Operator options shared by the binary and the library.

use std::path::PathBuf;
use std::time::Duration;

use index_format::DEFAULT_CHUNK_SIZE;
pub use index_format::DEFAULT_MAX_ENTRIES;

pub const DEFAULT_SCRAPE_URL: &str = "https://archive.org/services/search/v1/scrape";
pub const DEFAULT_QUERY: &str = "*:*";
pub const DEFAULT_USER_AGENT: &str = "index-crawler/0.1";
pub const DEFAULT_PAGE_SIZE: u32 = 10_000;
pub const DEFAULT_MIN_INTERVAL_MS: u64 = 2_000;
pub const DEFAULT_SORT_BUDGET: u64 = 256 * 1024 * 1024;
pub const DEFAULT_ROLLUP_AFTER: u32 = 8;
pub const DEFAULT_OVERLAP_SECS: u64 = 172_800;
pub const DEFAULT_MIN_PERCENT: u32 = 90;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Full,
    Refresh,
    Rollup,
}

#[derive(Clone, Debug)]
pub struct Options {
    pub mode: Mode,
    pub data: PathBuf,
    pub state: PathBuf,
    pub query: String,
    pub scrape_url: String,
    pub page_size: u32,
    pub min_interval: Duration,
    pub user_agent: String,
    pub sort_budget: u64,
    pub chunk_size: u32,
    pub max_entries: u32,
    pub rollup_after: u32,
    pub overlap: Duration,
    pub min_percent: u32,
    pub allow_shrink: bool,
    pub replace: bool,
    /// Refuse a `full` below this many records when the installed index has
    /// no record count. `None` leaves that publish to the percent guard,
    /// which does not refuse a zero count.
    pub min_records: Option<u64>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            mode: Mode::Full,
            data: PathBuf::new(),
            state: PathBuf::new(),
            query: DEFAULT_QUERY.to_string(),
            scrape_url: DEFAULT_SCRAPE_URL.to_string(),
            page_size: DEFAULT_PAGE_SIZE,
            min_interval: Duration::from_millis(DEFAULT_MIN_INTERVAL_MS),
            user_agent: DEFAULT_USER_AGENT.to_string(),
            sort_budget: DEFAULT_SORT_BUDGET,
            chunk_size: DEFAULT_CHUNK_SIZE,
            max_entries: DEFAULT_MAX_ENTRIES,
            rollup_after: DEFAULT_ROLLUP_AFTER,
            overlap: Duration::from_secs(DEFAULT_OVERLAP_SECS),
            min_percent: DEFAULT_MIN_PERCENT,
            allow_shrink: false,
            replace: false,
            min_records: None,
        }
    }
}
