use std::net::SocketAddr;
use std::path::PathBuf;

use clap::Parser;

use crate::plan;

#[derive(Parser, Debug, Clone)]
#[command(
    name = "index-load",
    version,
    about = "Build a seeded index, start index-server on loopback, and write a load report"
)]
pub struct Args {
    /// `index-server` binary to spawn.
    #[arg(long)]
    pub server: PathBuf,
    /// Data directory. Replaced on each run.
    #[arg(long, default_value = "target/index-load/data")]
    pub data: PathBuf,
    /// Where to write result.json and report.md. Does not touch thresholds.md.
    #[arg(long, default_value = "docs/load")]
    pub out_dir: PathBuf,
    #[arg(long, default_value_t = plan::DEFAULT_RECORDS)]
    pub records: u64,
    #[arg(long, default_value_t = plan::DEFAULT_SEGMENT_ENTRIES)]
    pub segment_entries: u64,
    #[arg(long, default_value_t = plan::DEFAULT_DELTA)]
    pub delta_records: u64,
    #[arg(long, default_value_t = plan::DEFAULT_SUCCESSOR)]
    pub successor_records: u64,
    #[arg(long, default_value_t = plan::DEFAULT_WINDOW_SECS)]
    pub window_secs: u64,
    #[arg(long, default_value_t = plan::DEFAULT_SEED)]
    pub seed: u64,
    #[arg(long, default_value = "127.0.0.1:18080")]
    pub http: SocketAddr,
    #[arg(long, default_value = "127.0.0.1:18081")]
    pub udp: SocketAddr,
    #[arg(long, default_value_t = plan::ABUSE_IDLE)]
    pub abuse_idle: usize,
    #[arg(long, default_value_t = plan::ABUSE_SLOW)]
    pub abuse_slow: usize,
    #[arg(long, default_value_t = plan::ABUSE_FLOOD)]
    pub abuse_flood: usize,
    #[arg(long, default_value_t = plan::ABUSE_UDP)]
    pub abuse_udp: usize,
    #[arg(long, default_value_t = plan::ABUSE_HOLD_SECS)]
    pub abuse_hold_secs: u64,
    /// Capacity sweep. No pass/fail. Writes sweep.json and sweep.md, not the counting report.
    #[arg(long)]
    pub sweep: bool,
    /// Seconds each sweep step is scheduled for.
    #[arg(long, default_value_t = 4)]
    pub sweep_window_secs: u64,
}
