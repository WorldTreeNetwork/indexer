//! BitTorrent tracker for mirrored infohashes. HTTP announce and scrape,
//! UDP BEP 15. Peer state is memory only. Contract:
//! `openspec/changes/add-serve-tracker/` and
//! `openspec/changes/update-tracker-membership-fairness/`.

mod bencode;
mod connid;
mod http;
mod membership;
mod swarm;
mod udp;

use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use anyhow::{Context, Result};
use tokio::sync::watch;
use tokio::task::JoinSet;

use crate::config::Config;
use crate::state::AppState;

pub use membership::{
    test_membership_apply_waiting, test_pause_membership, TEST_MEMBERSHIP_DELAY_MS,
};

/// Returned when `max_extra` is full and the infohash is new.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtraCapFull;

const CAP: usize = 1_000_000;

/// Tracker settings. Numeric caps are clamped in [`Runtime::new`].
#[derive(Clone, Debug)]
pub struct TrackerConfig {
    pub udp_addr: SocketAddr,
    pub announce_urls: Vec<String>,
    pub trust_forwarded_for: bool,
    pub interval_secs: u64,
    pub min_interval_secs: u64,
    pub max_swarms: usize,
    pub max_peers_per_swarm: usize,
    pub max_peers_total: usize,
    pub max_peers_per_ip: usize,
    pub max_extra: usize,
    pub negative_cache: usize,
    pub negative_ttl: Duration,
    pub membership_per_sec: u32,
    pub membership_per_source_per_sec: u32,
    pub membership_inflight: usize,
    pub membership_source_cap: usize,
    pub announce_per_sec: u32,
}

impl Default for TrackerConfig {
    fn default() -> Self {
        TrackerConfig {
            udp_addr: SocketAddr::from(([127, 0, 0, 1], 0)),
            announce_urls: Vec::new(),
            trust_forwarded_for: false,
            interval_secs: 1800,
            min_interval_secs: 60,
            max_swarms: 16_384,
            max_peers_per_swarm: 50,
            max_peers_total: 65_536,
            max_peers_per_ip: 64,
            max_extra: 16,
            negative_cache: 65_536,
            negative_ttl: Duration::from_secs(600),
            membership_per_sec: 256,
            membership_per_source_per_sec: 32,
            membership_inflight: 8,
            membership_source_cap: 4096,
            announce_per_sec: 8192,
        }
    }
}

impl TrackerConfig {
    fn clamped(mut self) -> Self {
        self.interval_secs = self.interval_secs.clamp(60, 86_400);
        self.min_interval_secs = self.min_interval_secs.clamp(1, self.interval_secs);
        self.max_swarms = self.max_swarms.min(CAP);
        self.max_peers_per_swarm = self.max_peers_per_swarm.min(CAP);
        self.max_peers_total = self.max_peers_total.min(CAP);
        self.max_peers_per_ip = self.max_peers_per_ip.min(CAP);
        self.max_extra = self.max_extra.min(CAP);
        self.negative_cache = self.negative_cache.min(CAP);
        self.membership_per_sec = self.membership_per_sec.min(100_000);
        self.membership_per_source_per_sec = self
            .membership_per_source_per_sec
            .min(self.membership_per_sec);
        self.membership_inflight = self.membership_inflight.min(64);
        self.membership_source_cap = self.membership_source_cap.min(CAP);
        self.announce_per_sec = self.announce_per_sec.min(100_000);
        self
    }

    fn life_ms(&self) -> u64 {
        self.interval_secs.saturating_mul(2_000)
    }
}

/// CLI flags flattened into `cli::ServeArgs`. Caps other than the ones below
/// stay struct fields so tests can shrink them.
#[derive(clap::Args, Debug, Clone)]
pub struct TrackerArgs {
    /// UDP tracker listen address.
    #[arg(long = "tracker-udp", default_value = "0.0.0.0:6969")]
    pub udp: SocketAddr,
    /// Public announce URL clients should use (repeatable).
    #[arg(long = "tracker-announce")]
    pub announce: Vec<String>,
    /// Trust the first parseable address in `X-Forwarded-For` on HTTP.
    #[arg(long = "tracker-trust-forwarded-for", default_value_t = false)]
    pub trust_forwarded_for: bool,
    #[arg(long = "tracker-interval-secs", default_value_t = 1800)]
    pub interval_secs: u64,
    #[arg(long = "tracker-max-swarms", default_value_t = 16_384)]
    pub max_swarms: usize,
    #[arg(long = "tracker-max-peers", default_value_t = 65_536)]
    pub max_peers: usize,
    #[arg(long = "tracker-max-peers-per-swarm", default_value_t = 50)]
    pub max_peers_per_swarm: usize,
}

impl TrackerArgs {
    pub fn to_config(&self) -> TrackerConfig {
        TrackerConfig {
            udp_addr: self.udp,
            announce_urls: self.announce.clone(),
            trust_forwarded_for: self.trust_forwarded_for,
            interval_secs: self.interval_secs,
            max_swarms: self.max_swarms,
            max_peers_total: self.max_peers,
            max_peers_per_swarm: self.max_peers_per_swarm,
            ..TrackerConfig::default()
        }
    }
}

pub struct Runtime {
    pub cfg: TrackerConfig,
    table: Mutex<swarm::Table>,
    gates: Mutex<membership::Gates>,
    udp_addr: Mutex<Option<SocketAddr>>,
    secret: [u8; 32],
}

impl Runtime {
    pub fn new(cfg: TrackerConfig) -> Result<Self> {
        let cfg = cfg.clamped();
        let mut secret = [0u8; 32];
        let mut f = std::fs::File::open("/dev/urandom").context("opening /dev/urandom")?;
        std::io::Read::read_exact(&mut f, &mut secret).context("reading /dev/urandom")?;
        let gates = membership::Gates::new(
            cfg.announce_per_sec,
            cfg.membership_per_sec,
            cfg.membership_per_source_per_sec,
            cfg.membership_inflight,
            cfg.membership_source_cap,
        );
        Ok(Runtime {
            cfg,
            table: Mutex::new(swarm::Table::new()),
            gates: Mutex::new(gates),
            udp_addr: Mutex::new(None),
            secret,
        })
    }

    pub fn register(&self, infohash: [u8; 20]) -> Result<(), ExtraCapFull> {
        self.table().register(infohash, self.cfg.max_extra)
    }

    pub fn unregister(&self, infohash: &[u8; 20]) {
        self.table().unregister(infohash);
    }

    pub fn udp_addr(&self) -> Option<SocketAddr> {
        *self.udp().lock().unwrap_or_else(|e| e.into_inner())
    }

    fn set_udp_addr(&self, addr: SocketAddr) {
        *self.udp().lock().unwrap_or_else(|e| e.into_inner()) = Some(addr);
    }

    fn table(&self) -> MutexGuard<'_, swarm::Table> {
        self.table.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn gates(&self) -> MutexGuard<'_, membership::Gates> {
        self.gates.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn udp(&self) -> &Mutex<Option<SocketAddr>> {
        &self.udp_addr
    }

    pub async fn announce(
        &self,
        app: &AppState,
        input: swarm::AnnounceIn,
        source: IpAddr,
    ) -> swarm::Outcome {
        let now = now_ms();
        if !self.gates().try_announce(now) {
            return swarm::Outcome::Failure("retry later");
        }
        let snap = app.current();
        let seq = snap.sequence();
        let begun = self.table().begin(&input, seq, now, &self.cfg);
        match begun {
            swarm::Begin::Done(out) => out,
            swarm::Begin::Lookup => self.lookup(app, snap, seq, input, source, now).await,
        }
    }

    async fn lookup(
        &self,
        app: &AppState,
        snap: std::sync::Arc<crate::state::Snapshot>,
        seq: u64,
        input: swarm::AnnounceIn,
        source: IpAddr,
        now: u64,
    ) -> swarm::Outcome {
        let Some(permit) = self.gates().try_lookup(now, source) else {
            return swarm::Outcome::Failure("retry later");
        };
        let delay = TEST_MEMBERSHIP_DELAY_MS.load(Ordering::SeqCst);
        let hash = input.infohash;
        let joined = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            if delay > 0 {
                std::thread::sleep(Duration::from_millis(delay));
            }
            let found = match snap.index().get_by_infohash(&hash) {
                Ok(v) => Ok(v.is_some()),
                Err(_) => Err(()),
            };
            membership::wait_before_apply();
            found
        })
        .await;
        let found = match joined {
            Ok(found) => found,
            Err(_) => return swarm::Outcome::Failure("retry later"),
        };
        let published = app.current().sequence();
        self.table()
            .apply(&input, seq, published, found, now_ms(), &self.cfg)
    }

    pub fn scrape(&self, hashes: &[[u8; 20]]) -> Vec<swarm::ScrapeSlot> {
        let now = now_ms();
        let life = self.cfg.life_ms();
        let table = self.table();
        hashes.iter().map(|h| table.scrape(h, now, life)).collect()
    }
}

static CLOCK_OFFSET_MS: AtomicU64 = AtomicU64::new(0);

/// Move expiry and the connection-id window. Test hook, not a supported API.
pub fn advance_test_clock(d: Duration) {
    CLOCK_OFFSET_MS.fetch_add(d.as_millis() as u64, Ordering::SeqCst);
}

pub(crate) fn now_ms() -> u64 {
    let real = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    real + CLOCK_OFFSET_MS.load(Ordering::SeqCst)
}

pub(crate) fn now_secs() -> u64 {
    now_ms() / 1000
}

pub fn routes() -> axum::Router<AppState> {
    http::routes()
}

/// Bind the UDP socket and run it until `rx` is set. Also sweeps expired entries.
pub async fn spawn(
    cfg: &Config,
    state: AppState,
    rx: watch::Receiver<bool>,
    tasks: &mut JoinSet<Result<()>>,
) -> Result<()> {
    let sock = tokio::net::UdpSocket::bind(cfg.tracker.udp_addr)
        .await
        .with_context(|| format!("binding UDP tracker on {}", cfg.tracker.udp_addr))?;
    let local = sock.local_addr()?;
    state.tracker().set_udp_addr(local);
    tracing::info!(%local, "UDP tracker listening");
    udp::spawn(sock, state.clone(), rx.clone(), tasks);
    let mut stop = rx;
    let sweep = state.clone();
    tasks.spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = stop.wait_for(|s| *s) => return Ok(()),
                _ = tick.tick() => {
                    let rt = sweep.tracker();
                    rt.table().sweep(now_ms(), rt.cfg.life_ms());
                }
            }
        }
    });
    Ok(())
}

#[cfg(test)]
mod config_tests {
    use super::*;

    #[test]
    fn per_source_rate_clamps_down_to_the_global_rate() {
        let cfg = TrackerConfig {
            membership_per_sec: 10,
            membership_per_source_per_sec: 100,
            membership_source_cap: usize::MAX,
            ..TrackerConfig::default()
        }
        .clamped();
        assert_eq!(cfg.membership_per_sec, 10);
        assert_eq!(cfg.membership_per_source_per_sec, 10);
        assert_eq!(cfg.membership_source_cap, CAP);
        let defaults = TrackerConfig::default();
        assert_eq!(defaults.membership_per_sec, 256);
        assert_eq!(defaults.membership_per_source_per_sec, 32);
        assert_eq!(defaults.membership_source_cap, 4096);
        assert!(defaults.membership_per_source_per_sec < defaults.membership_per_sec);
    }
}
