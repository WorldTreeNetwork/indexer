# add-mesh-transport

> **ACTIVE BUILD**

## Why
mesh-core (landed b8574fe) decides which chunk to ask for and checks what
comes back, and it will not touch a socket. Peers still have to reach each
other. A browser can open a WebRTC data channel; it cannot open a raw QUIC
socket to another browser. A native peer can speak QUIC to another native
peer and, the spike showed, WebRTC to a browser. The HTTP server already
serves chunks. It should introduce peers and nothing else, and stay the
place a chunk comes from when no peer has it.

## What
- New crate `crates/mesh-transport` (package `mesh-transport`, lib
  `mesh_transport`, native binary `mesh-peer`). It embeds `mesh-core` and
  moves whole mesh messages over one reliable ordered session per peer.
  `mesh-peer` is a client, as the browser tab is. The one server binary
  remains `index-server`.
- Browser target: wasm32, the browser's own `RTCPeerConnection` and
  `WebSocket` through `web-sys`. No Rust WebRTC stack on wasm.
- Native target: `str0m` 0.26 for WebRTC to browsers, `quinn` for QUIC to
  other native peers. Feature `native-peer` is off by default and cfg-gated
  off wasm. `mesh-peer` requires it. `cargo build -p index-server` does not
  enable it, so that binary does not link `str0m` or `quinn`. Building
  `index-server` and `mesh-transport --features native-peer` in one Cargo
  invocation can unify the feature; the demo builds them as two commands.
- Signalling hub in this crate (sans-IO, bounded). `index-server` grows a
  WebSocket route that calls the hub and only relays signalling. Chunk
  bytes stay on `GET /chunks/{root}`.
- A demo page that connects, fetches, and shows counters plus one item
  lookup. Not a search UI.
- Capability `mesh-transport` (ADDED).

## Impact
- Capabilities: ADDED `mesh-transport`. `serve-http` is not modified: the
  chunk route is reused as it stands. The server crate gains a route,
  a config field and a CLI flatten, which is the plug-in FACT 13 already
  describes.
- ADRs: proposed ADR-003, recorded in `design.md`, folds into
  `ARCHITECTURE.md` at fold time.

## User journey & surfaces
Who: a person running `index-server` with a data directory, plus a native
`mesh-peer` and a browser tab on the demo page.

Working. Both peers open `GET /mesh/v1`, join the manifest they verified,
and each fetches a chunk the other holds. The page shows per-session chunk
counters and one record from `GET /v1/items/{identifier}`. Those two chunks
do not hit `GET /chunks/{root}`. A chunk neither peer holds does.

Empty. The swarm has no other peer. Chunks the user asked for are wanted
at `Urgent`. mesh-core raises `Unavailable` only for that priority, once
per episode, after `unavailable_after_ms`. The peer fetches each one from
`GET /chunks/{root}`. A `Background` want is not fetched from HTTP.
Counters stay at zero peer chunks. The lookup still renders.

Failed. The data channel or QUIC stream dies, or the WebSocket closes.
The peer calls `close_session` and re-wants chunks that session was
serving, at `Urgent`, which arms the HTTP fallback. A failed fetch is
retried by calling `want` again after 5 seconds, at most 8 times. The
page shows the session closed and the chunk arrived from the seed.

Off. `index-server serve --mesh-disable` does not expose `/mesh/v1`.
Peers that are pointed at it use the HTTP seed only. No public STUN server
is contacted unless the operator set `--mesh-stun`.

## Out of scope
- Editing `crates/mesh-core` or `crates/index-format` (landed).
- Mirroring item bytes, a search UI, accounts, and multi-node clustering
  (campaign non-goals).
- Running or bundling a TURN relay. Peers that cannot punch through use HTTP.
- Hard-coding a third-party STUN server.
- `webrtc-rs` and libdatachannel.
- Transport-level fragmentation of mesh messages. mesh-core already slices
  a chunk to the reported capacity.
- The serve-tracker and serve-index-torrent routes. This change only adds
  the mesh signalling merge, and only while it holds the `index-server` lease.
