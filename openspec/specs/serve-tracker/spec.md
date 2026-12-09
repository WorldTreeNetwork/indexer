# serve-tracker Specification

## Purpose

An HTTP and UDP BitTorrent tracker in the index-server process for infohashes the mirrored index contains, plus a small set registered explicitly (the index torrent), with read-only scrape, per-entry expiry and eviction, membership checks kept off the hot path, and a client address taken from a trusted proxy only when one is configured: from a PROXY protocol header at connection start when `--proxy-protocol` is on, otherwise from `X-Forwarded-For`. Torznab item magnets do not name this tracker unless an operator lists it as a Torznab tracker; the catalogue's own torrent announces to it.

## Requirements

### Requirement: HTTP tracker for mirrored infohashes
The server SHALL answer `GET` and `POST` `/announce` for an infohash that
is in the served index, or registered with
`AppState::register_tracked_infohash`, with HTTP 200 and a bencoded
dictionary. Compact mode (the `compact` parameter absent or `1`) SHALL
return `peers` as 6-byte IPv4 entries and `peers6` as 18-byte IPv6
entries. `compact=0` SHALL return a list of dictionaries with `ip`,
`peer id` and `port` for both families. The response SHALL omit every
entry whose `peer_id` equals the announcer's, in both families, and
SHALL contain at most 50 entries counting both lists together. A peer
entry SHALL be one endpoint, the source address of that announce plus
the announced port. On HTTP that source address is the client address
defined by the trusted-proxy rule. On UDP the source address is the
socket address of the datagram. A second announce of the same pair SHALL refresh
that entry. An announce from another address, including the other
family, SHALL store a second entry. Each entry SHALL keep its own
`peer_id` and its own last-announce time. Counts SHALL include the
announcer's entries. The parameters `ip`, `ipv4`, and `ipv6` SHALL be
ignored. `info_hash` and `peer_id` SHALL be raw 20-byte values.

#### Scenario: two HTTP peers see each other
- GIVEN a mirrored infohash and two clients with different peer ids
- WHEN each announces that infohash over HTTP
- THEN each response's compact peer list contains the other's address and listen port, and no entry with the announcer's own peer id

#### Scenario: one peer id announced on both families is two entries
- GIVEN one peer id announces a mirrored infohash from IPv4 and from IPv6
- WHEN a third client announces over IPv4
- THEN the IPv4 list contains the first client's IPv4 entry and the IPv6 list contains its IPv6 entry
- AND the first client's own IPv4 response contains neither of its entries

#### Scenario: unmirrored infohash is refused
- GIVEN an infohash that is not in the index and not registered
- WHEN a client announces it
- THEN the response is a failure reason `unregistered torrent`, no peer is stored, and a repeat announce does not read another index chunk

#### Scenario: client-supplied ip is ignored
- GIVEN a mirrored infohash
- WHEN a client announces with `ip` set to a different address
- THEN the peer list shows the socket address, not the parameter

#### Scenario: a trusted proxy stores the client, not the proxy
- GIVEN the TCP peer is inside a trusted proxy CIDR
- WHEN a client announces over HTTP with `X-Forwarded-For` set to one untrusted address
- THEN the peer list shows that address and the announced port, not the proxy socket

### Requirement: UDP tracker with connection ids
The server SHALL speak BEP 15 on one UDP socket. It SHALL NOT answer an
announce or a scrape unless the connection id matches a stateless MAC of
the source address for the current 60-second bucket or the previous two
buckets, so an id remains valid for at least two minutes and at most
three. A connect request SHALL use protocol id `0x41727101980` and the
reply SHALL be 16 bytes. A wrong protocol id SHALL get no reply. An
announce or scrape with a bad connection id SHALL get an error whose
message is `Connection ID missmatch` and SHALL NOT change peer state.
IPv4 peer entries SHALL be 6 bytes and IPv6 entries SHALL be 18 bytes,
chosen from the source family, except an IPv4-mapped IPv6 source which
SHALL be stored and answered as one IPv4 entry. Every UDP reply SHALL be
at most 1024 bytes. The UDP IP field SHALL be ignored. The reply SHALL
omit every entry whose `peer_id` equals the announcer's.

#### Scenario: two UDP peers see each other
- GIVEN a mirrored infohash
- WHEN two clients each connect and announce from IPv4
- THEN each announce reply uses 6-byte peers and contains the other's address and listen port

#### Scenario: announce without a valid connection id
- WHEN a client announces without connecting, or with a connection id issued to a different source address, or with one older than three minutes
- THEN the reply is the mismatch error and no peer is stored

#### Scenario: reply stays small
- GIVEN more than 50 peers in a swarm
- WHEN a client announces over UDP
- THEN the reply is at most 1024 bytes and contains at most 50 peers

### Requirement: Scrape
Scrape SHALL be read-only. It SHALL NOT create a swarm, SHALL NOT call
the index, and SHALL NOT mutate the peer table. HTTP `GET` and `POST`
`/scrape` SHALL return a `files` dictionary with one raw infohash key
per requested unique hash, each with `complete`, `downloaded`, and
`incomplete`. UDP scrape SHALL return one 12-byte slot per requested
hash, in order, repeating a duplicated hash. A hash with no existing
swarm — unknown, not mirrored, or mirrored with no announce yet — SHALL
report zeros on both transports. A request with zero hashes or more than
74 SHALL be `invalid request`. `complete` and `incomplete` SHALL leave
expired entries out and the scrape SHALL NOT remove them. `downloaded`
SHALL be the swarm's saturating `u32`, incremented once per accepted
`completed` announce, and SHALL NOT change during a scrape. It SHALL
increment again if that entry completes after `stopped`, expiry, or
eviction. Evicting the swarm SHALL drop the
counter. An entry that never sent `completed` SHALL NOT increment it.
It MAY reset on restart.

#### Scenario: counts follow the swarm
- GIVEN one seeder (`left` 0) and one leecher have announced a mirrored infohash
- WHEN a client scrapes it over HTTP and over UDP
- THEN complete/seeders is 1 and incomplete/leechers is 1

#### Scenario: a hash with no swarm is zeros
- WHEN a client scrapes an infohash that has no swarm
- THEN the HTTP `files` entry is zeros, the UDP slot is zeros, and no swarm is created

### Requirement: Expiry, stop, and eviction
Each peer entry SHALL expire `interval * 2` seconds after its own last
announce (default interval 1800). Expired entries SHALL be removed by a
later announce on that swarm and by the sweeper, not by scrape. A
`stopped` announce SHALL remove only the entry for the address it
arrived from. Peer state SHALL stay within the configured caps. A new
entry past the per-swarm or total cap SHALL evict the oldest announce.
A new swarm past the swarm cap SHALL evict the least recently active
swarm. A new address past the per-address cap SHALL be refused with
`retry later` and no insert. Each entry SHALL charge one address, so
the per-address map SHALL NOT exceed the peer cap (the 4 MiB line at
the default cap and a 64-byte counter). No client input SHALL
grow tracker memory past those caps.

#### Scenario: a silent peer expires
- GIVEN a peer has announced
- WHEN the clock advances past two intervals and the swarm is scraped
- THEN the incomplete count is 0 and the scrape leaves the entry in place
- AND the next announce on that swarm, or the sweeper, removes it

#### Scenario: the oldest peer is evicted
- GIVEN a swarm already at its peer cap
- WHEN a new peer id announces
- THEN the peer with the oldest announce is gone and the new peer is stored

#### Scenario: completed counts again after eviction
- GIVEN a peer sent `completed` and was then evicted
- WHEN that peer id sends `completed` again
- THEN `downloaded` is 2

#### Scenario: a full address is refused without eviction
- GIVEN an address is already at the per-address cap
- WHEN a new peer announces from that address
- THEN the response is `retry later` and no existing peer was evicted

#### Scenario: repeated and oversized queries are rejected
- WHEN an announce repeats `port`, or contains a bare `%`, or the query string is longer than 4096 bytes
- THEN the response is `invalid request` and no peer is stored

### Requirement: Membership stays off the hot path
The tracker SHALL NOT call the index on a scrape. On an announce it
SHALL NOT call the index for a swarm whose stored sequence equals the
sequence of the one `Arc<Snapshot>` that request loaded
(`Snapshot::sequence()`, the manifest sequence), for an extra-registered
infohash, or for an infohash in the negative cache for that same
sequence. A cold check SHALL run only when a per-source token, a global
rate token, and an in-flight permit are all held, and SHALL otherwise
return `retry later` without caching and without writing a peer. The
global rate defaults to 256 per second. The per-source rate defaults to
32 per second. The in-flight permit count defaults to 8, with no queue.
The three SHALL be taken together or not at all. A refusal from the
per-source bucket SHALL NOT take a global token or a permit. A source
that still has a per-source token SHALL NOT lose it when the global
bucket or the permit semaphore is what refuses.

The membership source SHALL be the client address of the request, as
the trusted-proxy rule defines it, after an IPv4-mapped IPv6 address
is stored as IPv4. With no trusted proxy configured, or when the TCP
peer is outside every trusted CIDR, that address is the socket
address. The tracker SHALL NOT use the parameters `ip`, `ipv4`, or
`ipv6`, or the UDP IP field as that source. A UDP announce has no
forwarded header, so its source is the socket address. An IPv4 source SHALL be
that one address. An IPv6 source SHALL be the /64 prefix, the first 64
bits. The tracker SHALL remember at most `membership_source_cap`
sources (default 4096). A source past that cap SHALL share one overflow
bucket at the per-source rate and SHALL NOT add a map entry. The number
of remembered sources SHALL NOT exceed the cap. Each remembered entry's
payload (the key plus the bucket) SHALL be at most 64 bytes, so the
default payload including the overflow bucket SHALL be at most 262208
bytes. `membership_per_source_per_sec`, when set above
`membership_per_sec`, SHALL be clamped down to the global rate. At the
defaults one source's bucket SHALL NOT be able to empty the global
bucket in a refill window. Setting the two rates equal means one source
can empty that window.

Distinct sources, each within its own per-source rate, SHALL still be
able to empty the global bucket together. While that bucket is empty,
a cold announce SHALL be `retry later` even from a source that has
tokens of its own. One host that changes only the low 64 bits of an
IPv6 address SHALL NOT gain a second bucket. One source MAY hold every
in-flight permit while its lookups run. Another source's cold announce
during that hold SHALL be `retry later` until a permit returns, and
that refusal SHALL NOT take a per-source token or a global token. That
hold is the lookup, not the token window. Once the first source's own
bucket is empty, its further announces SHALL NOT take permits. After a
permit returns, a source that still has a per-source token and a global
token SHALL be admitted.

A remembered source holds a deficit when `available(now)` is below the
bucket capacity. That is the count the next take would spend. Once a
refill window has elapsed, `available` returns capacity, the same count
a new bucket returns, and the stored token field is stale until that
take. A source in that state holds no deficit. Removing it and letting
the same source return inserts a new bucket that also grants one burst
of `capacity` on the next take, so the admission decision does not
change. The next refill of a re-inserted bucket is not earlier than the
refill the kept bucket would have used. A source that still holds a
deficit SHALL NOT be removed. Replacing that entry with a new bucket
would grant `capacity` tokens inside the same window instead of the
tokens still left.

When the map is at the cap and the source is not remembered, the
tracker SHALL drop every remembered source that holds no deficit before
it uses the overflow bucket. That sweep SHALL run at most once per
refill window, 1000 ms from the previous sweep, and SHALL visit at most
`membership_source_cap` entries. An announce in the rest of that window
SHALL NOT walk the map. The sweep does not take a per-source token, a
global token, or a permit. The number of remembered sources SHALL NOT
exceed the cap. After the sweep, overflow SHALL be used only when the
map is still at the cap, which means every remaining source held a
deficit at that sweep. At the default that is 4096 sources that each
spent a token inside one refill window. A source whose window elapses
after the sweep keeps its slot until the next sweep, at most one window
later. Ordinary turnover SHALL be reclaimed on that sweep. It SHALL NOT
leave every later source on the overflow bucket until the process exits.

Inside the window where every remembered source holds a deficit, one
overflow source SHALL be able to empty the shared overflow bucket and
make another overflow source's cold announce `retry later`, while a
source that was kept because it still holds a deficit draws its own
bucket. Every client with the same membership key SHALL share that bucket.
Clients that arrive on one socket that is not a trusted proxy SHALL
share that socket's bucket, and a forwarded header on that socket
SHALL NOT split them. Clients that arrive through one trusted proxy
with distinct resolved client addresses SHALL NOT share a bucket.
Two addresses in one IPv6 /64 share a bucket the same way, including
when those addresses were taken from a trusted proxy. The promise that
one address's flood does not refuse another's
first mirrored announce applies only when the two sockets have distinct
membership keys, separate buckets, the global bucket and the announce
bucket both still have tokens, and an in-flight permit is free after
the flood's admitted lookups have finished. It does not apply to two
sockets that share a /64, an overflow bucket, or an untrusted proxy socket, and it
does not apply while every permit is held.

A dropped HTTP request SHALL NOT abort a lookup that already holds a
permit, and SHALL NOT let in-flight lookups exceed that cap. A lookup
that holds a permit SHALL keep that snapshot alive, including its
mapped packs and chunk cache, until the lookup returns. At most 8
lookups do so at the default, each only for its own lookup. The lookup
SHALL allocate and decode in proportion to entries sharing the 8-byte
infohash prefix, as `Index::find_by_infohash` does, not in proportion
to full-hash matches. The client SHALL NOT be able to create those
collisions, because it chooses the query and not the index contents. At
129 million uniform infohashes the expected prefix cohort is about
`7×10⁻¹²`. A lookup result SHALL be applied only when the published
snapshot's sequence is still the sequence of the snapshot that lookup
read. Adopting a manifest SHALL store the new snapshot and SHALL NOT
bump a side counter or clear the table. A swarm or negative answer
whose sequence differs SHALL NOT be served. The negative entry SHALL be
dropped when an announce for that hash loads a different sequence. The
swarm SHALL be dropped and refused when the re-check finds the hash
gone and not extra-registered, and SHALL otherwise take the loaded
snapshot's sequence. The negative cache's size, TTL, and which hashes
it stores SHALL be unchanged by the per-source bucket.

#### Scenario: a tombstone refuses the next announce
- GIVEN a swarm for an infohash that a reload tombstones
- WHEN the peer announces again
- THEN the response is `unregistered torrent` and the swarm is gone

#### Scenario: a newly indexed hash is not stuck negative
- GIVEN an infohash was refused and then a reload adds it
- WHEN a client announces it
- THEN the announce succeeds

#### Scenario: a late lookup does not stamp the new snapshot
- GIVEN a membership lookup is paused before it is applied
- WHEN a reload adopts a new manifest and the lookup then finishes
- THEN its result is not cached and the announce is `retry later`

#### Scenario: a second cold lookup waits for no queue
- GIVEN the in-flight permit count is 1 and one lookup is still inside the index
- WHEN another unknown infohash is announced
- THEN that announce is `retry later` and does not start a second lookup

#### Scenario: one address cannot spend another address's first announce
- GIVEN two socket addresses with distinct membership keys and separate buckets, the per-source rate lower than the global rate, and both the global bucket and the announce bucket still holding tokens
- WHEN the first address announces more unknown infohashes than its per-source rate, over HTTP and over UDP, and those admitted lookups have finished so an in-flight permit is free
- THEN that address receives `retry later` for the excess
- AND the second address's first announce of a mirrored infohash is not `retry later`
- AND this promise does not cover two addresses that share one /64, one overflow bucket, or one socket

#### Scenario: a held permit refuses without spending tokens
- GIVEN one source holds every in-flight permit inside a lookup, and another source has its own bucket
- WHEN the second source announces a cold infohash
- THEN the response is `retry later`
- AND neither that source's bucket nor the global bucket loses a token
- AND after the permit is released, with both budgets still holding tokens, that announce is admitted

#### Scenario: overflow is shared only while remembered sources hold a deficit
- GIVEN the source cap is full of sources that hold a deficit, and two further addresses are not remembered
- WHEN those two announce inside that same refill window
- THEN they share the overflow bucket, so emptying it refuses the other
- AND a remembered source that still holds tokens is not `retry later`

#### Scenario: a refilled cap gives a new source its own bucket
- GIVEN the source cap is full and a refill window has passed, so every remembered source holds no deficit
- WHEN two new addresses each announce a cold infohash, and one of them then announces more unknown infohashes than its per-source rate
- THEN each new address is remembered with its own bucket
- AND the second address's first announce is not `retry later` because of the first address's flood
- AND the number of remembered sources does not exceed the cap

#### Scenario: eviction inside one window does not grant a new burst
- GIVEN a remembered source has spent part of its bucket and the refill window has not elapsed
- WHEN the map is at the cap and other new sources arrive
- THEN that source is not removed
- AND a further announce from it inside the window cannot take more tokens than it had left

#### Scenario: reclaim sweeps at most once per window
- GIVEN the map is at the cap
- WHEN several new sources arrive inside one refill window, and more arrive only after that window
- THEN the map is walked at most once in the first window, visiting at most `membership_source_cap` entries
- AND it is walked again only after the window, again visiting at most the cap

#### Scenario: a forwarded header does not mint a bucket
- GIVEN no trusted proxy is configured, or the socket is outside every trusted CIDR, and two announces come from the same socket
- WHEN their `X-Forwarded-For` values differ
- THEN they draw the same per-source bucket
- AND a third announce from a different socket does not draw that bucket

#### Scenario: a trusted proxy splits membership by client
- GIVEN the socket is inside a trusted proxy CIDR and two announces come from that socket
- WHEN their `X-Forwarded-For` values are two distinct untrusted IPv4 addresses
- THEN they draw two per-source buckets
- AND a third announce from a different socket draws neither bucket

#### Scenario: one IPv6 /64 is one source
- GIVEN two IPv6 addresses that share the first 64 bits, and a third whose prefix differs
- WHEN each would open a membership bucket
- THEN the first two share a bucket and the third does not

#### Scenario: the source map stops at the cap
- GIVEN `membership_source_cap` is 2 and the refill window has not elapsed
- WHEN four distinct IPv4 addresses each announce an unknown infohash
- THEN at most two sources are remembered
- AND the third and fourth share one bucket, so emptying it refuses both

### Requirement: Extra tracked infohashes
`AppState::register_tracked_infohash([u8; 20]) -> Result<(), ExtraCapFull>`
SHALL make the tracker serve that infohash even though it is not in the
index. It SHALL be idempotent, SHALL survive reloads, and SHALL NOT be
persisted. When `max_extra` (default 16) is already full, a new hash
SHALL return `Err(ExtraCapFull)` and the set SHALL be unchanged.
`unregister_tracked_infohash` SHALL remove that registration and SHALL
mark the swarm stale for the published snapshot. The next announce SHALL
drop the swarm if the hash is also absent from the index. Scrape SHALL
NOT perform that re-check.

#### Scenario: a registered hash is tracked
- GIVEN an infohash that is not in the index
- WHEN it is registered and a client announces it
- THEN the announce succeeds

#### Scenario: the cap is enforced
- GIVEN `max_extra` distinct hashes are already registered
- WHEN another new hash is registered
- THEN the result is `Err(ExtraCapFull)`

### Requirement: Forwarded-for is opt-in and addresses stay in the swarm
The client address SHALL be the socket address unless
`--trusted-proxy` names at least one CIDR. The flag SHALL be
repeatable. Each value SHALL be `<ip>/<prefix>`. A value that is not
a CIDR SHALL refuse to start. An empty list, the default, SHALL
ignore `X-Forwarded-For` on every surface this rule feeds.

`--proxy-protocol` SHALL be off by default. With it off, the server
SHALL NOT read a PROXY protocol header. `--forwarded-for-scope` SHALL
be `request` or `connection`. The default SHALL be `request`. Omitting
the flag SHALL be `request`. A value that is neither SHALL refuse to
start. UDP SHALL NOT read the flag; a UDP announce keeps the socket
address.

`request` SHALL run the walk below on every request. That is today's
behaviour. It is the scope for a proxy that sets `X-Forwarded-For` on
every request and may reuse one upstream connection for different
clients. It is not safe behind the Mjolnir gateway, which replaces
`X-Forwarded-For` with the connection's peer address on the first
request of a connection and then copies later requests raw, so a later
request can supply its own header.

`connection` SHALL resolve the client address once, from the first
request the server parses on that connection, whatever the route, and
SHALL reuse that address for every later request on the connection.
`X-Forwarded-For` on a later request SHALL be ignored. The address
taken from the first request SHALL be the result of the walk below, so
a first request with no usable header latches the socket address. A
missing header, an unparseable token, and a header whose every
parseable address is trusted are not usable and latch the socket
address. The latch SHALL be taken for a request the server parsed even
when that request is not an announce, stores no peer, or is answered
with an error. Two requests on one connection SHALL resolve to one
address, so they SHALL share that address's membership bucket and that
address's mesh per-IP identity. A later header SHALL NOT mint a second
bucket or a second mesh identity on that connection.

That first request is one the proxy stamped only when the proxy and
this server agree on where the head ends. The Mjolnir gateway at
`7748f64d` finds the head at the first `\r\n\r\n` and copies any other
byte through, including a bare LF. This server, like `httparse`, ends
a head on `\n\n` as well. Under `connection`, when the TCP peer is
inside a trusted CIDR and no PROXY header was accepted, the server
SHALL read the first head itself, up to the first `\r\n\r\n`, before
it serves the connection. A `\n` not preceded by `\r`, or a `\r` not
followed by `\n`, in that head SHALL close the connection with no HTTP
response and SHALL NOT store a peer. A head of 8192 bytes with no
`\r\n\r\n`, or no terminator within 5 seconds, SHALL close the same
way. The read SHALL run on that connection's task and SHALL NOT stall
acceptance of other connections. A head whose every line ending is
CRLF SHALL be served, and the latch SHALL be the walk of that head.
`request` SHALL NOT do this read. The production unit SHALL NOT gain
`--trusted-proxy` except in the same change that enforces this close.

`connection` is unsafe when one server connection can carry two
clients. A proxy that rewrites every request and reuses an upstream
connection, including an HTTP/2 proxy that multiplexes clients, SHALL
stay on `request`. When the server accepts HTTP/2, concurrent streams
on one connection SHALL latch whichever request is resolved first, and
the others SHALL reuse that address. The Mjolnir gateway speaks
HTTP/1.1 to this server and maps one client connection to one backend
connection, which is the proxy `connection` is for.

`--forwarded-for-scope connection` with an empty trusted list SHALL
still start, SHALL log one warning, and SHALL behave as today: nothing
is trusted, so every request uses the socket address.

When `--proxy-protocol` is off and the trusted list is non-empty, the
server SHALL take a client address from `X-Forwarded-For` only when
the TCP peer address is inside one of those CIDRs. It SHALL walk the
header from the right and take the first address that is not itself
inside a trusted CIDR. A token that does not parse as an address,
including an empty token, SHALL end the walk, and the socket address
SHALL be used. The walk SHALL NOT skip that token. A missing header,
or a header whose every parseable address is trusted, SHALL fall back
to the socket address. The header SHALL NOT be read when the TCP peer
is outside every trusted CIDR. IPv4-mapped IPv6 addresses SHALL be
folded to IPv4 before the CIDR check and before the address is used.
Multiple `X-Forwarded-For` fields SHALL be read in order as one list.
Under `request`, that walk runs for the request being served. Under
`connection`, that walk runs only for the first parsed request on the
connection, and later requests use the latched result.

When `--proxy-protocol` is on, the HTTP listener SHALL apply one order
to every connection, before any route including `/announce`, `/scrape`,
and the `/mesh/v1` upgrade. The header read SHALL run on that
connection's task and SHALL NOT stall acceptance of other connections.

1. Accept the TCP connection.
2. If the trusted list is empty, or the TCP peer address (folded) is
   outside every trusted CIDR, leave the bytes untouched and serve
   HTTP as today. A leading PROXY header SHALL NOT be honoured. Those
   bytes are the HTTP request.
3. Otherwise read one PROXY protocol header, version 1 or version 2,
   with a timeout of 5 seconds. Version 1 SHALL be at most 107 bytes
   including the trailing CRLF. Version 2 SHALL be the 16-byte prefix
   plus the declared address length, and that length SHALL be refused
   when it is greater than 2048, without reading the declared body.
   Version 2 TLVs SHALL be skipped and SHALL NOT be interpreted. A
   timeout, an early close, or a malformed header SHALL close the
   connection without serving it. The server SHALL count each such
   refusal and SHALL write at most one log line per second for them.
   That line SHALL NOT contain the address claimed in the header and
   SHALL NOT contain the header bytes.
4. A valid header with a TCP source address (version 1 `TCP4` or
   `TCP6`, version 2 command PROXY with family TCP-over-IPv4 or
   TCP-over-IPv6) SHALL make that source IP, folded, the client
   address of every request on the connection. `X-Forwarded-For`
   SHALL be ignored on that connection, including when the source
   address is itself inside a trusted CIDR, and including a later
   request on the same connection.
5. Version 1 `UNKNOWN`, version 2 command LOCAL, and version 2 command
   PROXY with family UNSPEC SHALL mean no address. The client address
   SHALL be the socket address, and `X-Forwarded-For` SHALL be ignored
   on that connection.
6. A version 2 PROXY command whose family is UDP or UNIX SHALL be
   malformed and SHALL close the connection.

After that accept path, one order decides the client address of every
parsed request, on every route:

1. An accepted PROXY header (a TCP source, or a no-address header)
   wins. That address is the client for every request on the
   connection. `X-Forwarded-For` is ignored. `--forwarded-for-scope`
   does not apply.
2. Otherwise, when the trusted list is empty or the TCP peer is
   outside every trusted CIDR, the client address is the socket
   address. `X-Forwarded-For` is ignored. The scope does not change
   the result.
3. Otherwise the peer is trusted and no PROXY address was accepted.
   Under `connection`, a first head that is not all CRLF closes the
   connection and stores nothing. A CRLF head is served. `request`
   runs the walk on this request. `connection` runs the walk on the
   first parsed CRLF request and reuses it afterwards.

What stays true on each path:

| Path | Header consumed | Client address | `X-Forwarded-For` |
| --- | --- | --- | --- |
| `--proxy-protocol` off, scope `request` | no | the walk on this request, or the socket | the walk on this request |
| `--proxy-protocol` off, scope `connection`, first head not all CRLF | no | connection closed | not served |
| `--proxy-protocol` off, scope `connection`, no latch yet | no | the walk on this request, then latched | the walk on this request |
| `--proxy-protocol` off, scope `connection`, latched | no | the latched address | ignored |
| on, peer not trusted | no | the socket | ignored, because the peer is not trusted |
| on, trusted, TCP source | yes | the PROXY source IP | ignored |
| on, trusted, no address | yes | the socket | ignored |
| on, trusted, malformed | connection closed | not served | not served |

That one address SHALL be the HTTP tracker peer address, the
membership source, and the mesh observed source IP. The tracker's
listen port SHALL remain the announced `port`, not the PROXY source
port. UDP SHALL keep the socket address and SHALL NOT read a PROXY
header or `X-Forwarded-For`. The tracker SHALL NOT write peer
addresses to logs at any level, and SHALL NOT return them except in
the peer list of an announce for the same swarm. With
`--proxy-protocol` on and no trusted CIDR, the server SHALL still
start, and every connection SHALL be served as today.

#### Scenario: the header is ignored by default
- GIVEN no trusted proxy is configured
- WHEN an announce carries `X-Forwarded-For` set to another address
- THEN the stored peer address is the socket address

#### Scenario: an untrusted socket cannot supply the header
- GIVEN a trusted proxy CIDR that does not contain the TCP peer
- WHEN an announce carries `X-Forwarded-For` set to another address
- THEN the stored peer address is the socket address

#### Scenario: the rightmost untrusted address is the client
- GIVEN `--proxy-protocol` is off and the TCP peer is inside a trusted proxy CIDR
- WHEN an announce carries `X-Forwarded-For: 203.0.113.9, 198.51.100.1` and `198.51.100.1` is inside a trusted CIDR and `203.0.113.9` is not
- THEN the stored peer address is `203.0.113.9` and the listen port from the request

#### Scenario: a missing header keeps the socket
- GIVEN `--proxy-protocol` is off and the TCP peer is inside a trusted proxy CIDR
- WHEN an announce carries no `X-Forwarded-For` header
- THEN the stored peer address is the socket address

#### Scenario: an unparseable token stops the walk
- GIVEN `--proxy-protocol` is off and the TCP peer is inside a trusted proxy CIDR
- WHEN an announce carries `X-Forwarded-For: 203.0.113.66, not-an-address`
- THEN the stored peer address is the socket address

#### Scenario: the flag without a trusted CIDR changes nothing
- GIVEN `--proxy-protocol` is on and no trusted proxy is configured
- WHEN a client announces with no PROXY header
- THEN the server answers and the stored peer address is the socket address

#### Scenario: an untrusted peer keeps today's announce
- GIVEN `--proxy-protocol` is on and the TCP peer is outside every trusted CIDR
- WHEN an announce carries `X-Forwarded-For` set to another address and the connection does not begin with a PROXY header
- THEN the stored peer address is the socket address

#### Scenario: an untrusted PROXY prefix stores nothing from the header
- GIVEN `--proxy-protocol` is on and the TCP peer is outside every trusted CIDR
- WHEN the connection begins with a valid PROXY header naming `203.0.113.9`
- THEN no peer is stored at `203.0.113.9`

#### Scenario: a version 1 source is the peer for the whole connection
- GIVEN `--proxy-protocol` is on and the TCP peer is inside a trusted CIDR
- WHEN a connection begins with `PROXY TCP4 203.0.113.9 192.0.2.1 51000 8097\r\n` and then sends two announces, the second carrying `X-Forwarded-For: 198.51.100.8`
- THEN both announces store the peer address `203.0.113.9` with the announced port
- AND neither stores `198.51.100.8`

#### Scenario: a version 2 source with a TLV is the peer
- GIVEN `--proxy-protocol` is on and the TCP peer is inside a trusted CIDR
- WHEN a connection begins with a version 2 PROXY header for TCP over IPv4 whose source is `203.0.113.40` and whose address block is longer than 12 bytes
- THEN the stored peer address is `203.0.113.40` and the listen port from the request

#### Scenario: a mapped PROXY source folds to IPv4
- GIVEN `--proxy-protocol` is on and the TCP peer is inside a trusted CIDR
- WHEN the header is version 1 `TCP6` with source `::ffff:203.0.113.8`
- THEN the stored peer address is `203.0.113.8`

#### Scenario: UNKNOWN and LOCAL keep the socket and ignore the header
- GIVEN `--proxy-protocol` is on and the TCP peer is inside a trusted CIDR
- WHEN the header is `PROXY UNKNOWN\r\n` or a version 2 LOCAL command, and the announce carries `X-Forwarded-For: 203.0.113.9`
- THEN the stored peer address is the socket address

#### Scenario: a malformed header stores no peer
- GIVEN `--proxy-protocol` is on and the TCP peer is inside a trusted CIDR
- WHEN the first bytes are an HTTP request, or a version 1 line with no CRLF in the first 107 bytes, or a version 2 header whose declared length is 2049
- THEN the connection is closed and the client receives no HTTP response
- AND no peer is stored

#### Scenario: refused headers do not flood the log
- GIVEN `--proxy-protocol` is on and the TCP peer is inside a trusted CIDR
- WHEN many connections send a malformed header in the same second
- THEN each connection is closed
- AND the server writes at most one log line that second
- AND that line does not contain a claimed client address

#### Scenario: two PROXY sources do not share a membership bucket
- GIVEN `--proxy-protocol` is on, the TCP peer is inside a trusted CIDR, and the per-source rate is lower than the global rate
- WHEN two announces come from that peer with two distinct PROXY source addresses, and one address then announces more unknown infohashes than its per-source rate
- THEN that address receives `retry later` for the excess
- AND the other address's first announce of a mirrored infohash is not `retry later`

#### Scenario: request scope reads each header on one connection
- GIVEN `--forwarded-for-scope` is unset or `request`, `--proxy-protocol` is off, and the TCP peer is inside a trusted CIDR
- WHEN one keep-alive connection sends two announces, the first with `X-Forwarded-For: 203.0.113.9` and the second with `X-Forwarded-For: 198.51.100.8`
- THEN the first stores `203.0.113.9` and the second stores `198.51.100.8`

#### Scenario: connection scope reuses the first address
- GIVEN `--forwarded-for-scope connection`, `--proxy-protocol` is off, and the TCP peer is inside a trusted CIDR
- WHEN one keep-alive connection sends two announces, the first with `X-Forwarded-For: 203.0.113.9` and the second with `X-Forwarded-For: 198.51.100.8`
- THEN both store the peer address `203.0.113.9`
- AND neither stores `198.51.100.8`
- AND both announces share `203.0.113.9`'s membership bucket

#### Scenario: a missing first header latches the socket
- GIVEN `--forwarded-for-scope connection`, `--proxy-protocol` is off, and the TCP peer is inside a trusted CIDR
- WHEN the first request on a connection carries no `X-Forwarded-For`, and a later announce on that connection carries `X-Forwarded-For: 203.0.113.9`
- THEN the stored peer address is the socket address

#### Scenario: the latch is the first parsed request
- GIVEN `--forwarded-for-scope connection`, `--proxy-protocol` is off, and the TCP peer is inside a trusted CIDR
- WHEN the first request on a connection is not an announce, stores no peer, and carries `X-Forwarded-For: 203.0.113.9`, and a later announce on that connection carries `X-Forwarded-For: 198.51.100.8`
- THEN the stored peer address is `203.0.113.9`

#### Scenario: a later header does not change the mesh identity
- GIVEN `--forwarded-for-scope connection`, `--proxy-protocol` is off, the TCP peer is inside a trusted CIDR, and `--mesh-per-ip` is 1
- WHEN one connection's first request carries `X-Forwarded-For: 203.0.113.9` and a later mesh upgrade on that connection carries `X-Forwarded-For: 198.51.100.8`
- THEN the connection counts as `203.0.113.9`
- AND a second connection whose first request resolves to `203.0.113.9` is refused by the per-IP cap
- AND a connection whose first request resolves to `198.51.100.8` is accepted

#### Scenario: connection scope with no trusted CIDR changes nothing
- GIVEN `--forwarded-for-scope connection` and no trusted proxy is configured
- WHEN the process starts and an announce carries `X-Forwarded-For` set to another address
- THEN the process is running and the stored peer address is the socket address

#### Scenario: a first head the proxy did not stamp stores nothing
- GIVEN `--forwarded-for-scope connection`, `--proxy-protocol` is off, and the TCP peer is inside a trusted CIDR
- WHEN the first bytes are `GET /announce?info_hash=aa&peer_id=bb&port=1111 HTTP/1.1\r\nHost: x\r\nX-Pad: a\nX-Forwarded-For: 203.0.113.66\n\nGET /nope HTTP/1.1\r\nHost: x\r\nX-Forwarded-For: 45.76.77.97\r\n\r\n`
- THEN the connection is closed and the client receives no HTTP response
- AND no peer is stored at `203.0.113.66` or at `45.76.77.97`

### Requirement: Torznab magnets name this tracker when asked
Item magnets SHALL NOT copy `tracker.announce_urls`. Their `tr`
parameters SHALL be the Torznab Archive tracker list and then each
`--torznab-tracker`, as `serve-torznab` defines. This tracker's announce
URL SHALL appear on an item magnet only when that URL is one of those
configured Torznab values. The server SHALL NOT invent an announce URL
from its bind address. The catalogue torrent SHALL still use
`tracker.announce_urls`.

#### Scenario: an explicit Torznab list is appended
- GIVEN the Archive tracker defaults, and both `--torznab-tracker` and `--tracker-announce` are set to different URLs
- WHEN a search returns an item
- THEN the magnet's `tr` values are the Archive trackers and then the `--torznab-tracker` list, in order, and the announce URL is absent

#### Scenario: announce URLs do not fill item magnets
- GIVEN no `--torznab-tracker` and one announce URL
- WHEN a search returns an item
- THEN the magnet's `tr` values are only the Archive tracker defaults

#### Scenario: a cleared Archive list leaves item magnets tracker-less
- GIVEN the Archive tracker list is cleared and no `--torznab-tracker` is set, whether or not an announce URL is set
- WHEN a search returns an item
- THEN the magnet has no `tr`
