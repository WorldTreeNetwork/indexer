## ADDED Requirements

### Requirement: Whole mesh messages on a reliable session
The transport SHALL give each mesh-core session reliable, ordered delivery
of whole mesh messages. A WebRTC data channel SHALL be created `ordered: true`
with neither `maxRetransmits` nor `maxPacketLifeTime`, and one channel message
SHALL be one mesh message. QUIC SHALL use one bidirectional stream per mesh
session, SHALL frame each message as a big-endian u32 length followed by that
many bytes, SHALL check the length against the session `max_recv` before
buffering, and SHALL NOT use datagrams. The reassembly buffer SHALL NOT grow
past that checked length. If the channel, the stream, or the read fails, resets,
or closes, the embedder SHALL call `close_session` and SHALL NOT keep sending
on that session.

#### Scenario: a failed channel closes only that session
- GIVEN a peer with two open mesh sessions
- WHEN one data channel closes
- THEN the embedder calls `close_session` for that session and the other session stays open

#### Scenario: an oversized QUIC length is not buffered
- GIVEN a QUIC session whose `max_recv` is 1 MiB
- WHEN the peer writes a length prefix greater than 1 MiB
- THEN the receiver closes the session and does not allocate a buffer of that length

### Requirement: WebRTC capacity is the negotiated channel maximum
The native peer SHALL use str0m with its SCTP maximum message size set to
1 MiB and its SCTP buffered amount set above one 1 MiB message. The browser
peer SHALL rewrite `a=max-message-size` in its offer to 1048576 before
`setLocalDescription`. The transport SHALL pass `min(negotiated max-message-size, 1 MiB)`
to `open_session` and SHALL NOT open the session before the data channel is
open. It SHALL NOT report a capacity larger than one channel message. It SHALL
NOT fragment or reassemble mesh messages itself. A negotiated capacity below
16 KiB SHALL NOT be passed to `open_session`; the channel SHALL be closed.

#### Scenario: a default chunk fits one Data message at the negotiated size
- GIVEN a channel whose negotiated maximum is 1048576
- WHEN mesh-core is opened with that capacity and sends a 256 KiB chunk
- THEN the chunk is one `Data` message and that message is at most 1048576 bytes

#### Scenario: the browser offer is munged before it is applied
- GIVEN a browser peer creating an offer
- WHEN `createOffer` returns an SDP advertising 262144
- THEN the SDP set as the local description advertises 1048576

### Requirement: Native WebRTC and native QUIC, browser WebRTC only
A native peer SHALL speak WebRTC (str0m) to a browser peer and QUIC (quinn)
to a native peer. A wasm32 peer SHALL speak WebRTC only, through
`web-sys` `RTCPeerConnection`, and the wasm32 build SHALL NOT link str0m,
quinn, or rustls. The native peer SHALL set its UDP socket send and receive
buffers to at least 4 MiB and SHALL drive str0m with at most one mutation
between full drains of `poll_output`. A `WouldBlock` send SHALL stay pending
until it is written.

#### Scenario: wasm32 build has no Rust WebRTC stack
- GIVEN the crate built for wasm32 with default features off
- WHEN its linked dependencies are listed
- THEN str0m, quinn, and rustls are absent and `web-sys` is present

### Requirement: QUIC peers pin the certificate from signalling
A native peer SHALL generate a self-signed certificate at startup and SHALL
present it with ALPN `mesh/1`. The SHA-256 of that certificate's DER encoding
SHALL be the fingerprint in the signalling offer or answer. Each side SHALL
accept the QUIC handshake only when the peer certificate's fingerprint equals
the fingerprint received on the signalling session for that peer. There SHALL
be no CA and no WebPKI check. A fingerprint mismatch SHALL close the connection
without calling `open_session`. Chunk acceptance SHALL remain mesh-core's
verification against the signed manifest; a peer that passed the fingerprint
check SHALL still be unable to store a chunk that fails that verification.

#### Scenario: a substituted certificate is rejected
- GIVEN a native peer that signalled fingerprint F
- WHEN the QUIC peer presents a certificate whose SHA-256 is not F
- THEN the connection is closed and no mesh session is opened

#### Scenario: a bad chunk is still rejected after a good handshake
- GIVEN a QUIC session whose fingerprints matched
- WHEN the peer sends a chunk whose bytes do not match the manifest
- THEN mesh-core does not keep the chunk

### Requirement: Signalling only introduces peers
The server SHALL expose mesh signalling as a WebSocket upgrade on
`GET /mesh/v1` and SHALL NOT accept chunk bytes on that socket. The route
SHALL NOT sit under the read-only CORS layer that allows only GET, HEAD, and
OPTIONS. `--mesh-disable` SHALL omit the route. The server SHALL assign each
connection a 16-byte random id and SHALL send it in a welcome message together
with the configured STUN list. The client SHALL NOT choose the id used to
route messages to it. The server SHALL set the sender id on every relayed
message. A `join` SHALL add manifest ids, at most 8 per connection, and SHALL set
that connection's transports to `["webrtc"]` or `["webrtc","quic"]`. A
`swarm` reply SHALL list other members as `{id, transports}`. A `quic`
offer SHALL include `addr` (`ip:port`) and `fingerprint`; a `webrtc` offer
SHALL include `sdp` and SHALL NOT include `addr`. An offer SHALL be
delivered only to a different live connection that shares a joined
manifest, and SHALL create a session id binding those two connections.
Later answer, ICE, and bye messages SHALL be relayed only when the sender is
one of those two connections. An offer to self, an unknown target, or a
session the sender is not part of SHALL be rejected and SHALL NOT be stored.
Each side SHALL send `bye` when its data channel or QUIC stream connects or
fails, and the server SHALL drop a signalling session 30 seconds after it
is created.

#### Scenario: a third peer cannot inject into a session
- GIVEN sessions bound to connections A and B
- WHEN connection C sends an answer or an ICE candidate for that session id
- THEN the server does not forward it and does not store it

#### Scenario: the chunk route is the only data path on the server
- GIVEN two peers exchanging a chunk the seeder holds
- WHEN the exchange finishes
- THEN the server saw signalling frames for that pair and did not serve that chunk on `GET /chunks/{root}`

### Requirement: Signalling state is bounded
The server SHALL keep signalling state only in memory in the one process.
It SHALL close new connections past 4096. It SHALL track at most 1024 swarms
and 64 peers per swarm. A joiner past the per-swarm cap SHALL receive
`swarm-full` and SHALL NOT be stored. It SHALL track at most 8 signalling sessions per
connection and 32 ICE relays per session; further ICE messages SHALL be
ignored. A signalling session ends at `bye` or at 30 seconds, so the cap
does not limit how many mesh sessions a peer may hold. A text frame larger than 65536 bytes, a binary frame, or more than
32 messages in a second SHALL close the connection. A connection idle for 60
seconds SHALL be closed. Disconnect SHALL drop that connection's memberships
and sessions and SHALL relay bye to the other side when it is still connected.
An empty swarm SHALL be deleted. The server SHALL NOT retain SDP bodies.

#### Scenario: a flood of joins does not grow without limit
- GIVEN a server at its swarm cap
- WHEN a new connection joins a fresh manifest id
- THEN the join is rejected and the number of swarms stays at the cap

#### Scenario: an oversized frame closes the socket
- GIVEN an open signalling connection
- WHEN the client sends a text frame of 65537 bytes
- THEN the connection is closed and no session is created from it

### Requirement: NAT fallback and no default STUN
The server SHALL advertise a STUN list that defaults to empty. The list SHALL
be configurable with repeatable `--mesh-stun` and SHALL NOT contain a
hard-coded third-party server. The server SHALL NOT run or bundle a TURN
relay. A browser peer SHALL pass that list to `RTCPeerConnection` and no other
ICE servers. A native QUIC offer SHALL carry the local UDP address in `addr`. When that
address is a private host address, the server SHALL rewrite the IP to the
signalling connection's observed source IP, keep the port, and SHALL NOT log
the address. The server SHALL NOT trust `X-Forwarded-For` or any other
forwarded header. A server-reflexive address the client learned from the
configured STUN list SHALL be relayed unchanged. A native peer SHALL offer
`quic` only when the target listed `quic`, and `webrtc` otherwise. Peers
that cannot connect SHALL still obtain chunks from `GET /chunks/{root}`.

#### Scenario: default configuration contacts no STUN server
- GIVEN a server started with no `--mesh-stun`
- WHEN a browser peer builds its `RTCPeerConnection`
- THEN the ICE server list is empty

#### Scenario: symmetric NAT still yields the chunk
- GIVEN two peers that never open a data channel or a QUIC stream
- WHEN one wants a chunk the server holds
- THEN the chunk is stored from `GET /chunks/{root}`

### Requirement: Peer addresses are not logged by default
The design SHALL state that WebRTC and QUIC reveal peer IP addresses to the
remote peer. The server SHALL NOT log socket addresses, SDP bodies, or ICE
candidate strings at info or warn. A debug log SHALL name the connection id
and SHALL NOT include the socket address.

#### Scenario: an ordinary session logs no address
- GIVEN default log level info
- WHEN two peers complete an offer and answer
- THEN the server log contains neither peer's IP address nor the SDP

### Requirement: HTTP is the seed of last resort
On mesh-core `Unavailable` for a root, the peer SHALL fetch
`GET /chunks/{root}` from the configured server once for that event and,
on a 200 body, SHALL call `insert_chunk`. The signalling socket SHALL NOT
carry that body. A fetch failure SHALL leave the chunk unstored until a later
event. The peer SHALL call `poll_transmit` for a session only when that
session's transport can accept one message of `send_limit` bytes (str0m
buffered space, or a bounded QUIC write of the length prefix plus the
message). If a message was already pulled and the transport cannot take it,
the peer SHALL call `close_session`.

#### Scenario: a chunk nobody has comes from HTTP
- GIVEN two peers and a root neither has marked
- WHEN a peer wants that root and the unavailable time passes
- THEN the peer stores the bytes from `GET /chunks/{root}` and the other peer did not send them

#### Scenario: backpressure does not pull a message the channel cannot take
- GIVEN a WebRTC session whose SCTP buffer cannot fit `send_limit` bytes
- WHEN the embedder looks for outbound mesh messages
- THEN it does not call `poll_transmit` for that session

### Requirement: Demo and native peer
The crate SHALL ship a native binary `mesh-peer` and a static demo page that
loads the wasm peer. The page SHALL connect to the configured server, fetch
wanted chunks, show per-session chunk counters, and show the record returned
by one `GET /v1/items/{identifier}` lookup. It SHALL NOT offer a search box
or a catalog browser. `mesh-peer` SHALL be able to serve that page for the demo.

#### Scenario: the page reports who served a chunk
- GIVEN a native peer holding a chunk and a browser peer that wants it
- WHEN the browser receives the chunk
- THEN the page shows a non-zero chunk count on that session and the lookup identifier's title

### Requirement: Journey
An automated test SHALL start `index-server` on a fixture, one native peer,
and headless Chromium running the wasm peer. Each peer SHALL hold a chunk
the other wants. The test SHALL count `GET /chunks/{root}` hits per root in front of the
server router. It SHALL assert from mesh-core session stats that each
peer served at least one chunk to the other, that those chunks were not served
by `GET /chunks/{root}`, and that a chunk neither peer holds is served by that
route. Chromium SHALL be started with mDNS host-candidate hiding disabled,
the same flag the spike used. The visual demo SHALL remain an unchecked EYES step with the commands
in `tasks.md`.

#### Scenario: browser and native trade chunks
- GIVEN a fixture of at least three chunks, the native peer holding the first and the browser holding the second
- WHEN each wants the chunk the other holds, and both want the third
- THEN each session's served-chunk count is at least one, the first two roots produce no chunk-route hit, and the third root is fetched from `GET /chunks/{root}`
