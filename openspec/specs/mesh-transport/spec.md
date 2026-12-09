# mesh-transport Specification

## Purpose

The transports that carry mesh-core sessions between peers: browser WebRTC (wasm, web-sys) and native WebRTC (str0m) and native QUIC (quinn), one whole mesh message per transport message on a reliable ordered session, a WebSocket signalling hub on the index-server HTTP listener that only introduces peers and holds bounded state, certificate pinning for QUIC, no default STUN or TURN, and HTTP as the seed of last resort. Ships the native mesh-peer binary and a demo page.

## Requirements

### Requirement: Whole mesh messages on a reliable session
The transport SHALL give each mesh-core session reliable, ordered delivery
of whole mesh messages. A WebRTC data channel SHALL be created `ordered: true`
with neither `maxRetransmits` nor `maxPacketLifeTime`, and one channel message
SHALL be one mesh message. QUIC SHALL use one bidirectional stream per mesh
session, SHALL frame each message as a big-endian u32 length followed by that
many bytes, SHALL check the length against the session `max_recv` before
buffering, and SHALL NOT use datagrams. A length of zero SHALL close the
session before a buffer is allocated. The reassembly buffer SHALL NOT grow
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
`setLocalDescription`. The transport SHALL set
`transport_capacity` to the minimum of the local advertised
`a=max-message-size`, the remote advertised value, and 1 MiB. A missing
`a=max-message-size` counts as 65536. A value of 0 counts as unlimited and
drops out of the minimum. The transport SHALL pass that capacity to
`open_session` and SHALL NOT open the session before the data channel is
open. It SHALL NOT report a capacity larger than one channel message. It SHALL
NOT fragment or reassemble mesh messages itself. A capacity below
16 KiB SHALL NOT be passed to `open_session`; the channel SHALL be closed.
A browser that answers SHALL rewrite `a=max-message-size` in its own
answer to 1048576 before `setLocalDescription`. It SHALL apply the offer
with `setRemoteDescription` as received and SHALL NOT rewrite that offer.
Capacity SHALL be computed from the remote description as received, never
from a copy this peer rewrote before applying it. On Chromium 158 that
answer rewrite is honored: the local description keeps 1048576, the native
peer reads 1048576 from the answer, and both sides enforce it (1048576
passes, 1048577 fails). A browser that does not keep the rewrite leaves
the remote advertisement at its unmunged value, 262144 on current
Chromium, and the capacity on that path is 262144. mesh-core already
slices a 256 KiB chunk into two `Data` messages at that capacity.

#### Scenario: a default chunk fits one Data message at the negotiated size
- GIVEN a channel whose local and remote `a=max-message-size` are both 1048576
- WHEN mesh-core is opened with that capacity and sends a 256 KiB chunk
- THEN the chunk is one `Data` message and that message is at most 1048576 bytes

#### Scenario: a side that stays at 262144 still carries the chunk
- GIVEN a local advertisement of 1048576 and a remote advertisement of 262144
- WHEN the session opens
- THEN the capacity is 262144 and a 256 KiB chunk is sent as two `Data` messages, each at most 262144 bytes

#### Scenario: a zero max-message-size does not collapse the capacity
- GIVEN a remote `a=max-message-size:0` and a local advertisement of 1048576
- WHEN the session opens
- THEN the capacity is 1048576

#### Scenario: the browser offer is munged before it is applied
- GIVEN a browser peer creating an offer
- WHEN `createOffer` returns an SDP advertising 262144
- THEN the SDP set as the local description advertises 1048576

#### Scenario: an answering browser rewrites its own answer
- GIVEN a browser that received an offer advertising 1048576, applied as received
- WHEN `createAnswer` returns an SDP advertising 262144
- THEN the SDP set as the local description advertises 1048576 and the capacity is read from the offer as received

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
without calling `open_session`. The offerer SHALL listen. The answerer
SHALL dial `addr` and open the one bidirectional stream. The offerer SHALL
match an incoming connection to a signalling session by that fingerprint
within 5 seconds, and SHALL hold at most 8 such connections. Chunk
acceptance SHALL remain mesh-core's verification against the signed
manifest; a peer that passed the fingerprint check SHALL still be unable
to store a chunk that fails that verification. A native peer SHALL start
at most one QUIC dial per remote connection id at a time, and at most 4
new dials per second. A dial that receives no packet SHALL be abandoned
after 3 seconds. A reconnect of the signalling socket assigns a new
connection id. After both sides reconnect, a second mesh session to the
same process is possible, because each side's connection id changed.
mesh-core accepts that duplicate. How many stay open is bounded by
`max_sessions`. The one-session table is keyed by the remote connection
id. When only A reconnects, A is assigned a new connection id and B keeps
its id. A still holds its mesh session under B's unchanged id. B has no
entry for A's new id, so B is the side that offers to that new id. A, the
side that reconnected, answers that offer with `bye`. The outcome is one
`bye` and no second mesh session.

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
that connection's transports to the recognized names in the `transports`
list. `webrtc` and `quic` are recognized. Any other name is ignored and
SHALL NOT be an error and SHALL NOT be stored. A `swarm` reply SHALL list
other members as `{id, transports}` containing only recognized names. An
offer whose `transport` is not `webrtc` or `quic` SHALL be ignored: no
error, no session, no stored record. A `quic` offer SHALL include `addr`
(`ip:port`) and `fingerprint`; a `webrtc` offer SHALL include `sdp` and
SHALL NOT include `addr`. An offer SHALL be
delivered only to a different live connection that shares a joined
manifest, and SHALL create a session id binding those two connections.
Later answer, ICE, and bye messages SHALL be relayed only when the sender is
one of those two connections. An offer to self, an unknown target, or a
session the sender is not part of SHALL be rejected and SHALL NOT be stored.
Each side SHALL send `bye` when its data channel or QUIC stream connects or
fails, and the server SHALL drop a signalling session 30 seconds after it
is created.

#### Scenario: an unknown transport name is ignored
- GIVEN a join whose `transports` are `["webrtc","other"]` and an offer whose `transport` is `other`
- WHEN the server handles them
- THEN the join is accepted with transports `["webrtc"]`, and the offer creates no session and no error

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
It SHALL close new connections past 4096, and past the configured
per-source-IP cap. That cap defaults to 32 and SHALL be set with
`--mesh-per-ip`. The observed source IP is the client address from the
trusted-proxy rule in `serve-tracker`. With no trusted proxy
configured, that address is the TCP peer address and the server SHALL
NOT read `X-Forwarded-For`. When the TCP peer is inside a configured
trusted CIDR, the observed source is that rule's client address, and
the cap counts that address rather than the proxy. When that rule fixed
the address from an accepted PROXY header, the upgrade request's
`X-Forwarded-For` SHALL NOT replace it. The comparison is
the full address, not an IPv6 /64. An IPv4-mapped socket is folded to
IPv4 before the comparison. `index-server` has no TLS of its own, so a
page served over https can open only `wss`, and a public deployment sits
behind a reverse proxy. With no trusted proxy configured, every mesh
connection then shares the proxy's address, and the cap is the size of
the whole mesh unless the operator raises it. Peers past the cap use
HTTP. It SHALL track at most 1024 swarms. Membership of a swarm is
every connection that joined an allowed manifest, bounded by those
connection caps, not by a per-swarm ceiling of 64. A `swarm` message SHALL
list at most 64 other members, a deterministic window over the member ids
starting at an offset taken from the viewer's connection id. It SHALL track
at most 8 signalling sessions per connection and 32 ICE relays per session;
further ICE messages SHALL be ignored. A signalling session ends at `bye`
or at 30 seconds, so the cap does not limit how many mesh sessions a peer
may hold. An `ice` candidate longer than 1024 bytes SHALL be `bad-message`
and SHALL NOT be relayed. A text frame larger than 65536 bytes, a binary
frame, or more than 32 messages in a second SHALL close that connection.
Each connection has an outbound queue of at most 128 KiB. When a relayed
frame does not fit in the target's queue, the hub SHALL drop that frame and
that signalling session and SHALL send the sender `peer-busy`. It SHALL NOT
close the target because a relay did not fit. A connection is closed for its
own oversize frame, its own rate, its own idle time, or its own queue
filling from the replies to its own `join`. A connection idle for 60
seconds SHALL be closed. Disconnect SHALL drop that connection's memberships
and sessions and SHALL relay bye to the other side when it is still
connected. An empty swarm SHALL be deleted. The server SHALL NOT retain SDP
bodies. A `join` SHALL be accepted only for a manifest id the server
currently serves or has served among its last 8 adopted manifests. Any other
id SHALL get `unknown-manifest` and SHALL NOT create a swarm. A client SHALL
send `join` again at least every 25 seconds while it wants to stay listed.

#### Scenario: a manifest the server does not serve creates no swarm
- GIVEN a server whose allowed manifest ids are full, or that has never served the offered id
- WHEN a connection joins an id outside the last 8 adopted manifests
- THEN the join is `unknown-manifest` and the swarm count does not grow

#### Scenario: a relay the target cannot queue does not drop the target
- GIVEN a signalling session whose target outbound queue has less than one frame of room
- WHEN the other side sends an offer or an ICE candidate
- THEN the sender receives `peer-busy`, the session is dropped, and the target connection stays open

#### Scenario: the per-source cap is the proxy's mesh size
- GIVEN a server behind a reverse proxy with the default per-source-IP cap of 32 and no trusted proxy configured
- WHEN a 33rd mesh connection arrives from that proxy
- THEN the connection is closed and that peer uses HTTP

#### Scenario: a trusted proxy counts each client toward the cap
- GIVEN `--proxy-protocol` is off, a trusted proxy CIDR that contains the TCP peer, and `--mesh-per-ip` is 1
- WHEN two mesh connections arrive from that peer with distinct untrusted `X-Forwarded-For` addresses
- THEN both connections are accepted
- AND a second connection that resolves to the first of those addresses is closed

#### Scenario: a PROXY source counts each client toward the cap
- GIVEN `--proxy-protocol` is on, a trusted proxy CIDR that contains the TCP peer, and `--mesh-per-ip` is 1
- WHEN two mesh connections arrive from that peer, each beginning with a PROXY header whose TCP source addresses differ
- THEN both connections are accepted
- AND a second connection whose PROXY source is the first of those addresses is closed

#### Scenario: a PROXY connection ignores X-Forwarded-For for the cap
- GIVEN `--proxy-protocol` is on, a trusted proxy CIDR that contains the TCP peer, and `--mesh-per-ip` is 1
- WHEN one mesh connection is accepted with a PROXY source address, and a second connection from the same peer uses that same PROXY source and a different `X-Forwarded-For`
- THEN the second connection is closed
- AND a third connection whose PROXY source is a different address is accepted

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
the address. That observed source IP is the same client address the
per-source cap uses. With no trusted proxy configured, the server SHALL
NOT trust `X-Forwarded-For` or any other forwarded header, so the rewrite
target is the TCP peer. When the TCP peer is inside a trusted CIDR, the
rewrite target is the client address from that rule. When that rule fixed
the address from an accepted PROXY header, the rewrite target SHALL be
that address and the upgrade's `X-Forwarded-For` SHALL NOT replace it. A server-reflexive address the client learned from the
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

#### Scenario: a trusted proxy rewrites a private QUIC address to the client
- GIVEN `--proxy-protocol` is off, the TCP peer is inside a trusted proxy CIDR, and the resolved client address is a public address
- WHEN a native peer offers a private host address on that connection
- THEN the relayed address uses the client address and keeps the offered port

#### Scenario: a PROXY source rewrites a private QUIC address
- GIVEN `--proxy-protocol` is on, the TCP peer is inside a trusted proxy CIDR, and the PROXY source is a public address
- WHEN a native peer offers a private host address on that connection and the upgrade carries a different `X-Forwarded-For`
- THEN the relayed address uses the PROXY source and keeps the offered port

### Requirement: Peer addresses are not logged by default
The design SHALL state that WebRTC and QUIC reveal peer IP addresses to the
remote peer. The server SHALL NOT log socket addresses, SDP bodies, or ICE
candidate strings at info or warn. A debug log SHALL name the connection id
and SHALL NOT include the socket address.

#### Scenario: an ordinary session logs no address
- GIVEN default log level info
- WHEN two peers complete an offer and answer
- THEN the server log contains neither peer's IP address nor the SDP

### Requirement: Who offers
When both peers can see each other, the side with the lower connection id
SHALL keep its offer. The other SHALL send `bye` for its own session and
SHALL answer the winner. A peer SHALL hold at most one mesh session per
remote connection id. The table is keyed by that remote id. A second
offer from an id that already keys a mesh session SHALL be answered with
`bye`. When only A reconnects, A is assigned a new connection id and B
keeps its id. A still holds its mesh session under B's unchanged id. B
has no entry for A's new id, so B SHALL offer to that new id. A, the side
that reconnected, SHALL answer that offer with `bye`. The outcome SHALL
be one `bye` and no second mesh session.

#### Scenario: glare keeps one session
- GIVEN two peers that each send an offer to the other before either answers
- WHEN the offers cross
- THEN the lower connection id's offer is the one that is answered, and exactly one mesh session opens

#### Scenario: one side reconnects and the other offers
- GIVEN peers A and B sharing one mesh session, A's table keyed by B's connection id and B's table keyed by A's connection id
- WHEN only A reconnects and is assigned a new connection id
- THEN B, which has no session keyed by A's new id, offers to that id, and A, which still holds the session keyed by B's unchanged id, answers with `bye`, and no second mesh session opens

### Requirement: HTTP is the seed of last resort
mesh-core raises `Unavailable` only for an `Urgent` want, and only once
until `want` is called again. The driver SHALL fetch `GET /chunks/{root}`
on that event. It SHALL NOT fetch HTTP for a `Background` want. On a 200
body no larger than the manifest's `chunk_size`, it SHALL call
`insert_chunk`. A longer body, or a `Content-Length` above `chunk_size`,
SHALL be discarded and treated as a failed fetch. The signalling socket
SHALL NOT carry that body. After a failed fetch the driver SHALL call
`want(root, Urgent)` again after 5 seconds, at most 8 times, while the
user still wants the chunk. When a mesh session closes, the driver SHALL
re-want, at `Urgent`, chunks that were in flight from that session and are
still missing, so the fallback arms. The peer SHALL call `poll_transmit`
for a session only when that session's transport can accept one message of
`send_limit` bytes: str0m `available()` at least `send_limit`, a browser
`bufferedAmount + send_limit` of at most 4 MiB, or an empty bounded QUIC
buffer of `send_limit + 4`. If a message was already pulled and the
transport cannot take it, the peer SHALL call `close_session`.

#### Scenario: a chunk nobody has comes from HTTP
- GIVEN a root neither peer has marked, wanted at `Urgent`
- WHEN the unavailable time passes
- THEN the peer stores at most `chunk_size` bytes from `GET /chunks/{root}` and the other peer did not send them

#### Scenario: a background want does not hit the seed while a peer might answer
- GIVEN a chunk wanted at `Background` and a swarm peer that has not yet sent a have-map
- WHEN `unavailable_after_ms` elapses
- THEN the driver does not call `GET /chunks/{root}` for it

#### Scenario: a failed fetch is re-armed
- GIVEN an `Unavailable` whose fetch returned 503
- WHEN 5 seconds pass and the user still wants the chunk
- THEN the driver calls `want` again at `Urgent`

#### Scenario: backpressure does not pull a message the channel cannot take
- GIVEN a WebRTC session whose SCTP buffer cannot fit `send_limit` bytes, or a browser channel whose `bufferedAmount + send_limit` exceeds 4 MiB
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
the same flag the spike used. The acceptance tests SHALL also cover a
browser as the WebRTC answerer, with the native peer creating the offer,
because random connection ids otherwise exercise only one of the two
WebRTC paths. The visual demo SHALL remain an unchecked EYES step with the commands
in `tasks.md`.

#### Scenario: browser and native trade chunks
- GIVEN a fixture of at least three chunks, the native peer holding the first and the browser holding the second
- WHEN each wants the other's chunk at `Background` and both want the third at `Urgent`
- THEN each session's served-chunk count is at least one, the first two roots produce no chunk-route hit, and the third root is fetched from `GET /chunks/{root}`
