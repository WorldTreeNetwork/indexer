## ADDED Requirements

### Requirement: HTTP tracker for mirrored infohashes
The server SHALL answer `GET` and `POST` `/announce` for an infohash that
is in the served index, or registered with
`AppState::register_tracked_infohash`, with HTTP 200 and a bencoded
dictionary. Compact mode (the `compact` parameter absent or `1`) SHALL
return `peers` as 6-byte IPv4 entries and `peers6` as 18-byte IPv6
entries. `compact=0` SHALL return a list of dictionaries with `ip`,
`peer id` and `port` for both families. The list SHALL omit the
announcing `peer_id` and SHALL contain at most 50 peers. Counts SHALL
include the announcer. The stored address SHALL be the request's source
address and the announced listen port. The `ip` parameter SHALL be
ignored. `info_hash` and `peer_id` SHALL be raw 20-byte values.

#### Scenario: two HTTP peers see each other
- GIVEN a mirrored infohash and two clients with different peer ids
- WHEN each announces that infohash over HTTP
- THEN each response's compact peer list contains the other's address and listen port, and not its own peer id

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
SHALL be stored and answered as IPv4. Every UDP reply SHALL be at most
1024 bytes. The UDP IP field SHALL be ignored.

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
HTTP `GET` and `POST` `/scrape` SHALL return a `files` dictionary of raw
infohashes that are mirrored or have a live swarm, each with `complete`,
`downloaded` and `incomplete`. An unmirrored hash SHALL be omitted. UDP
scrape SHALL return one 12-byte slot per requested hash, in order, with
zeros for an unmirrored hash, and SHALL NOT create a swarm for it. A
request with zero hashes or more than 74 SHALL be `invalid request`.
`downloaded` SHALL count distinct peers that sent a `completed` event
since process start and MAY reset on restart. A seeder that never sent
`completed` SHALL NOT increment it.

#### Scenario: counts follow the swarm
- GIVEN one seeder (`left` 0) and one leecher have announced a mirrored infohash
- WHEN a client scrapes it over HTTP and over UDP
- THEN complete/seeders is 1 and incomplete/leechers is 1

#### Scenario: HTTP omits an unknown hash
- WHEN a client scrapes an infohash that is not mirrored and has no swarm
- THEN the HTTP `files` dictionary omits it, and the UDP slot is zeros

### Requirement: Expiry, stop, and eviction
A peer SHALL be dropped `interval * 2` seconds after its last announce
(default interval 1800) and SHALL be dropped immediately on `stopped`.
Peer state SHALL stay within the configured caps. A new peer past the
per-swarm or total cap SHALL evict the oldest announce. A new swarm past
the swarm cap SHALL evict the least recently active swarm. A new address
past the per-address cap SHALL be refused with `retry later` and no
insert. No client input SHALL grow tracker memory past those caps.

#### Scenario: a silent peer expires
- GIVEN a peer has announced
- WHEN the clock advances past two intervals and the swarm is scraped
- THEN that peer is absent and the incomplete count is 0

#### Scenario: the oldest peer is evicted
- GIVEN a swarm already at its peer cap
- WHEN a new peer id announces
- THEN the peer with the oldest announce is gone and the new peer is stored

### Requirement: Membership stays off the hot path
The tracker SHALL NOT call the index on an announce or scrape for a swarm
already validated at the current manifest generation, for an
extra-registered infohash, or for an infohash in the negative cache for
that generation. A cold check SHALL run only when a membership token is
available (default 32 per second) and SHALL otherwise return `retry later`
without caching and without writing a peer. Adopting a manifest SHALL
clear the negative cache and SHALL leave swarms in place until the next
announce or scrape re-checks them. A swarm whose infohash has left the
index and is not extra-registered SHALL then be dropped and refused.

#### Scenario: a tombstone refuses the next announce
- GIVEN a swarm for an infohash that a reload tombstones
- WHEN the peer announces again
- THEN the response is `unregistered torrent` and the swarm is gone

#### Scenario: a newly indexed hash is not stuck negative
- GIVEN an infohash was refused and then a reload adds it
- WHEN a client announces it
- THEN the announce succeeds

### Requirement: Extra tracked infohashes
`AppState::register_tracked_infohash([u8; 20]) -> Result<(), ExtraCapFull>`
SHALL make the tracker serve that infohash even though it is not in the
index. It SHALL be idempotent, SHALL survive reloads, and SHALL NOT be
persisted. When `max_extra` (default 16) is already full, a new hash
SHALL return `Err(ExtraCapFull)` and the set SHALL be unchanged.
`unregister_tracked_infohash` SHALL remove that registration. The next
announce SHALL drop the swarm if the hash is also absent from the index.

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
