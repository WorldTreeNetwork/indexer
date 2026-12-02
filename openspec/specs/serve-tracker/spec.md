# serve-tracker Specification

## Purpose

An HTTP and UDP BitTorrent tracker in the index-server process for infohashes the mirrored index contains, plus a small set registered explicitly (the index torrent), with read-only scrape, per-entry expiry and eviction, membership checks kept off the hot path, opt-in forwarded-for, and Torznab magnets that name this tracker.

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
the announced port. A second announce of the same pair SHALL refresh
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
sequence. A cold check SHALL run only when both a rate token (default 32
per second) and an in-flight permit (default 8, no queue) are held, and
SHALL otherwise return `retry later` without caching and without writing
a peer. A dropped HTTP request SHALL NOT abort a lookup that already
holds a permit, and SHALL NOT let in-flight lookups exceed that cap. A
lookup that holds a permit SHALL keep that snapshot alive, including its
mapped packs and chunk cache, until the lookup returns. At most 8
lookups do so, each only for its own lookup. The lookup SHALL allocate
and decode in proportion to entries sharing the 8-byte infohash prefix,
as `Index::find_by_infohash` does, not in proportion to full-hash
matches. The client SHALL NOT be able to create those collisions,
because it chooses the query and not the index contents. At 129 million
uniform infohashes the expected prefix cohort is about `7×10⁻¹²`. A
lookup result SHALL be applied only
when the published snapshot's sequence is still the sequence of the
snapshot that lookup read. Adopting a manifest SHALL store the new
snapshot and SHALL NOT bump a side counter or clear the table. A swarm
or negative answer whose sequence differs SHALL NOT be served. The
negative entry SHALL be dropped when an announce for that hash loads a
different sequence. The swarm SHALL be dropped and refused when the
re-check finds the hash gone and not extra-registered, and SHALL
otherwise take the loaded snapshot's sequence.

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
Trusting `X-Forwarded-For` SHALL be off unless
`tracker.trust_forwarded_for` is set. When it is set, HTTP SHALL store
the first parseable address in that header. The tracker SHALL NOT write
peer addresses to logs at any level, and SHALL NOT return them except in
the peer list of an announce for the same swarm.

#### Scenario: the header is ignored by default
- GIVEN trust-forwarded-for is off
- WHEN an announce carries `X-Forwarded-For` set to another address
- THEN the stored peer address is the socket address

#### Scenario: the header is used when enabled
- GIVEN trust-forwarded-for is on
- WHEN an announce carries `X-Forwarded-For: 203.0.113.9`
- THEN the stored peer address is `203.0.113.9` and the listen port from the request

### Requirement: Torznab magnets name this tracker when asked
When `torznab.trackers` is non-empty, magnet `tr` parameters SHALL be
that list and SHALL ignore `tracker.announce_urls`. When
`torznab.trackers` is empty and `tracker.announce_urls` is non-empty,
magnets SHALL use `announce_urls` in order. When both are empty, magnets
SHALL have no `tr`. The server SHALL NOT invent an announce URL from its
bind address.

#### Scenario: an explicit Torznab list wins
- GIVEN both `--torznab-tracker` and `--tracker-announce` are set
- WHEN a search returns an item
- THEN the magnet's `tr` values are the Torznab list, in order

#### Scenario: announce URLs fill an empty Torznab list
- GIVEN no Torznab tracker is configured and one announce URL is
- WHEN a search returns an item
- THEN the magnet has one `tr` for that announce URL

#### Scenario: neither list leaves magnets tracker-less
- GIVEN both lists are empty
- WHEN a search returns an item
- THEN the magnet has no `tr`
