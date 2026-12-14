//! Command line. Later lanes flatten their own `clap::Args` into [`ServeArgs`].

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use clap::{Args, Parser, Subcommand};
use index_format::{Entry, FsStore, SignedManifest, VerifyingKey};

use crate::config::Config;
use crate::state::{hex, unhex};
use crate::{store, testing};

#[derive(Parser, Debug)]
#[command(
    name = "index-server",
    version,
    about = "Serve the Internet Archive torrent index"
)]
pub struct Cli {
    #[command(subcommand)]
    pub cmd: Cmd,
}

#[derive(Subcommand, Debug)]
pub enum Cmd {
    /// Serve the data directory.
    /// Boxed: the flattened operator args are much larger than the other commands.
    Serve(Box<ServeArgs>),
    /// Write packs for a signed manifest from an FsStore chunk directory and install it.
    Import(ImportArgs),
    /// Write a small synthetic signed data directory (demo / smoke tests).
    Fixture(FixtureArgs),
    /// List or delete segment files the installed manifest does not reference.
    Gc(crate::gc::GcArgs),
}

#[derive(Args, Debug)]
pub struct ServeArgs {
    /// Data directory (manifest.ixsm + segments/).
    #[arg(long)]
    pub data: PathBuf,
    /// Trusted publisher Ed25519 public key, 64 hex digits.
    #[arg(long)]
    pub publisher_key: String,
    #[arg(long, default_value = Config::DEFAULT_HTTP)]
    pub http: SocketAddr,
    /// Poll manifest.ixsm every N seconds (0 = only on SIGHUP).
    #[arg(long, default_value_t = Config::DEFAULT_RELOAD_SECS)]
    pub reload_secs: u64,
    /// Verified chunks kept by the lookup index cache.
    #[arg(long, default_value_t = Config::DEFAULT_LOOKUP_CACHE_CHUNKS)]
    pub lookup_cache_chunks: usize,
    #[command(flatten)]
    pub torznab: crate::torznab::TorznabArgs,
    #[command(flatten)]
    pub tracker: crate::tracker::TrackerArgs,
    #[command(flatten)]
    pub client_addr: crate::client_addr::ClientAddrArgs,
    #[command(flatten)]
    pub index_torrent: crate::index_torrent::IndexTorrentArgs,
    #[command(flatten)]
    pub mesh: crate::mesh::MeshSignalArgs,
    #[command(flatten)]
    pub search: crate::ranked::SearchArgs,
    #[command(flatten)]
    pub library: crate::library::Args,
}

#[derive(Args, Debug)]
pub struct ImportArgs {
    #[arg(long)]
    pub data: PathBuf,
    #[arg(long)]
    pub publisher_key: String,
    /// Signed manifest file to install.
    #[arg(long)]
    pub manifest: PathBuf,
    /// FsStore directory holding the chunks (one file per hex root).
    #[arg(long)]
    pub chunks: PathBuf,
}

#[derive(Args, Debug)]
pub struct FixtureArgs {
    /// Output data directory (must not hold a manifest yet).
    #[arg(long)]
    pub out: PathBuf,
    #[arg(long, default_value_t = 5000)]
    pub records: usize,
    #[arg(long, default_value_t = 16384)]
    pub chunk_size: u32,
    /// Key seed byte; the public key is printed.
    #[arg(long, default_value_t = 7)]
    pub seed: u8,
}

pub fn parse_key(s: &str) -> Result<VerifyingKey> {
    let b = unhex::<32>(s.trim()).ok_or_else(|| anyhow!("publisher key must be 64 hex digits"))?;
    VerifyingKey::from_bytes(&b).map_err(|e| anyhow!("publisher key: {e}"))
}

impl ServeArgs {
    pub fn to_config(&self) -> Result<Config> {
        let mut tracker = self.tracker.to_config();
        tracker.trusted_proxies =
            crate::client_addr::TrustedProxies::from_cidrs(self.client_addr.trusted_proxy.clone());
        Ok(Config {
            http_addr: self.http,
            reload_interval: (self.reload_secs > 0).then(|| Duration::from_secs(self.reload_secs)),
            lookup_cache_chunks: self.lookup_cache_chunks,
            torznab: self.torznab.to_config(),
            tracker,
            index_torrent: self.index_torrent.to_config(),
            mesh: self.mesh.to_config(),
            search: self.search.to_config(),
            library: self.library.config()?,
            proxy_protocol: self.client_addr.proxy_protocol,
            forwarded_for_scope: self.client_addr.forwarded_for_scope,
            ..Config::new(&self.data, parse_key(&self.publisher_key)?)
        })
    }
}

pub fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    match Cli::parse().cmd {
        Cmd::Serve(a) => {
            let cfg = a.to_config()?;
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?
                .block_on(async move {
                    let server = crate::start(cfg).await?;
                    server.run_until_signal().await
                })
        }
        Cmd::Import(a) => {
            let key = parse_key(&a.publisher_key)?;
            let bytes = std::fs::read(&a.manifest)
                .with_context(|| format!("reading {}", a.manifest.display()))?;
            let signed = SignedManifest::from_bytes(bytes).map_err(|e| anyhow!("{e}"))?;
            let src = FsStore::open(&a.chunks).map_err(|e| anyhow!("{e}"))?;
            let r = store::import(&a.data, &signed, &key, &src)?;
            println!(
                "installed sequence {}: wrote {:?}, kept {:?}, checked {:?}",
                r.sequence, r.written, r.kept, r.checked
            );
            Ok(())
        }
        Cmd::Fixture(a) => {
            if store::manifest_path(&a.out).exists() {
                return Err(anyhow!("{} already holds a manifest", a.out.display()));
            }
            let entries = testing::synthetic_records(a.records)
                .into_iter()
                .map(Entry::Live)
                .collect();
            let f = testing::Fixture::create(
                &a.out,
                testing::test_key(a.seed),
                a.chunk_size,
                1 << 22,
                entries,
            )?;
            println!("{}", hex(&f.public_key().to_bytes()));
            Ok(())
        }
        Cmd::Gc(a) => crate::gc::run(&a),
    }
}
