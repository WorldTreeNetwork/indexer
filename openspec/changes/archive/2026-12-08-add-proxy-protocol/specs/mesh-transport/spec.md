## MODIFIED Requirements

### Requirement: Signalling state is bounded
<!-- base: de000e0c36d20e1307a3050244dd3965e821de51 openspec/specs/mesh-transport/spec.md -->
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
<!-- base: de000e0c36d20e1307a3050244dd3965e821de51 openspec/specs/mesh-transport/spec.md -->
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
