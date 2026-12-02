//! Open-loop load harness for `index-server`.
//!
//! The binary builds a seeded index, starts the server on loopback, and writes
//! `result.json` plus `report.md`. It does not edit `docs/load/thresholds.md`.

mod abuse;
mod catalog;
mod cli;
mod drive;
mod generate;
mod plan;
mod procinfo;
mod report;
mod run;
mod server;
mod stats;
mod sweep;

pub use cli::Args;
pub use run::execute;
