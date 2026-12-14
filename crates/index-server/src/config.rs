//! Server configuration. Later lanes add fields here, each with a default in
//! [`Config::new`], so `Config { field: x, ..Config::new(dir, key) }` keeps
//! compiling in tests.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use index_format::VerifyingKey;

#[derive(Clone, Debug)]
pub struct Config {
    /// Data directory: `manifest.ixsm` + `segments/s{seq:020}.seg`.
    pub data_dir: PathBuf,
    /// The only publisher whose manifests are adopted.
    pub publisher_key: VerifyingKey,
    /// HTTP listen address; port 0 picks an ephemeral port.
    pub http_addr: SocketAddr,
    /// Read a PROXY protocol header from a trusted peer. Off matches today's listener.
    pub proxy_protocol: bool,
    /// `request` walks each header. `connection` latches the first parsed request.
    pub forwarded_for_scope: crate::client_addr::ForwardedForScope,
    /// Poll `manifest.ixsm` this often; `None` = only on SIGHUP / `AppState::reload`.
    pub reload_interval: Option<Duration>,
    /// Re-read the manifest on SIGHUP (unix).
    pub reload_on_sighup: bool,
    /// Verified chunks the lookup `Index` keeps (each `chunk_size` bytes).
    pub lookup_cache_chunks: usize,
    /// Torznab API settings (tracker list for magnets, bounds).
    pub torznab: crate::torznab::TorznabConfig,
    /// BitTorrent tracker settings (UDP bind, announce URLs, caps).
    pub tracker: crate::tracker::TrackerConfig,
    /// Index-as-torrent settings (webseed URL, on/off).
    pub index_torrent: crate::index_torrent::IndexTorrentConfig,
    /// Mesh signalling (`GET /mesh/v1`). The server only relays offers.
    pub mesh: crate::mesh::MeshSignalConfig,
    /// Ranked title index for `/v1/search` (`--search*` flags).
    pub search: crate::ranked::SearchConfig,
    pub library: crate::library::Config,
}

impl Config {
    pub const DEFAULT_HTTP: &'static str = "0.0.0.0:8080";
    pub const DEFAULT_RELOAD_SECS: u64 = 30;
    pub const DEFAULT_LOOKUP_CACHE_CHUNKS: usize = 256;

    /// Defaults; `http_addr` is `127.0.0.1:0` (tests), the CLI overrides it.
    pub fn new(data_dir: impl Into<PathBuf>, publisher_key: VerifyingKey) -> Self {
        Config {
            data_dir: data_dir.into(),
            publisher_key,
            http_addr: SocketAddr::from(([127, 0, 0, 1], 0)),
            proxy_protocol: false,
            forwarded_for_scope: crate::client_addr::ForwardedForScope::Request,
            reload_interval: Some(Duration::from_secs(Self::DEFAULT_RELOAD_SECS)),
            reload_on_sighup: true,
            lookup_cache_chunks: Self::DEFAULT_LOOKUP_CACHE_CHUNKS,
            torznab: Default::default(),
            tracker: Default::default(),
            index_torrent: Default::default(),
            mesh: Default::default(),
            search: Default::default(),
            library: Default::default(),
        }
    }
}
