//! Mesh transport for the index server.
//!
//! `signal` is the sans-IO signalling hub. It builds on every target, including
//! `wasm32`, and is what `index-server` links. Native WebRTC and QUIC are behind
//! the `native-peer` feature. The browser peer is `web`, compiled only for
//! `wasm32`.
//!
//! Contract: `openspec/changes/add-mesh-transport/`.

pub mod candidate;
pub mod capacity;
pub mod dial;
pub mod driver;
pub mod frame;
pub mod ids;
pub mod seed;
pub mod signal;

#[cfg(all(feature = "native-peer", not(target_arch = "wasm32")))]
pub mod native;

#[cfg(target_arch = "wasm32")]
pub mod web;

pub use capacity::{munge_max_message_size, transport_capacity, ADVERTISED_MAX, MISSING_MMS};
pub use dial::{DialAction, Dialer, PeerKind, RemoteView};
pub use ids::ConnId;
pub use signal::{Full, Hub, HubConfig, HubStats, Output};
