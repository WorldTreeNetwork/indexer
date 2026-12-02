//! One server binary for the Internet Archive torrent index.
//!
//! This crate serves the `index-format` index over HTTP from memory-mapped
//! segment packs and is the host later protocol lanes plug into (Torznab,
//! BitTorrent tracker, index-as-torrent, mesh signalling). Contract:
//! `openspec/changes/add-serve-http/`.
//!
//! Plug-in points:
//! - HTTP routes: a module with `pub fn routes() -> Router<AppState>`, merged
//!   in [`app::router`].
//! - Other listeners: a `spawn` call in [`app::start`] that adds a task to the
//!   server's `JoinSet` and watches the shutdown channel.
//! - Config: a field on [`Config`] (with a default in [`Config::new`]) and a
//!   flattened `clap::Args` struct in [`cli::ServeArgs`].

pub mod app;
pub mod cli;
pub mod config;
pub mod http;
pub mod index_torrent;
pub mod state;
pub mod store;
pub mod testing;
pub mod torznab;
pub mod tracker;

pub use app::{router, start, RunningServer};
pub use config::Config;
pub use state::{AppState, ChunkHandle, ReloadOutcome, Snapshot};
pub use tracker::ExtraCapFull;
