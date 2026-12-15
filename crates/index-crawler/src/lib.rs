//! Resumable crawl of the Internet Archive scrape API into an
//! [`index_server::store::Publisher`] data directory.
//!
//! `total` is never a progress, completeness, or termination signal. Fetching
//! stops when a page has no `cursor`. A page whose identifiers rewind or
//! repeat is discarded, and so is a page whose items contradict a checkable
//! term of the query. The default `*:*` query has no such term; a per-request
//! fields token is what keeps a stale body from being spooled as that crawl.
//! `full` will not replace an installed index with a much smaller base unless
//! the operator passes `--allow-shrink`. `--min-records` can refuse a `full`
//! when the installed index has no record count, which is the case the
//! percent guard does not cover.

pub mod archive;
mod clock;
pub mod library;
pub mod options;
mod publish;
mod records;
mod run;
pub mod scrape;
mod sort;
mod state;

pub use clock::{Clock, ManualClock, SystemClock};
pub use options::{Mode, Options};
pub use publish::{lookup, public_hex};
pub use run::{run, Hooks, Report};
pub use scrape::{ReqwestTransport, ScrapeRequest, ScrapeResponse, ScrapeTransport};
