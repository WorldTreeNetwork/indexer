# Design: add-serve-tracker

## Context
The index holds about 129 million infohashes (FACT 4). `Index::get_by_infohash`
confirms membership by walking per-segment infohash blocks and, on a cache
miss, copying and re-hashing a 256 KiB chunk (FACT 15). An announce is the
hottest request a tracker has, so that lookup cannot sit on the hot path.

Peer state lives in this process only. Restarts forget it. There is no
private-tracker auth. The up/down counters clients send are stored and
ignored. The next lane (serve-index-torrent) will publish the index itself
as a torrent whose infohash is **not** a record in the index; the tracker
must be able to host that swarm too.

Plug-in points are FACT 13. This lane adds one module, one `Config` field,
one flattened CLI struct, one `.merge`, and one `spawn`. Two extra edits are
required by the protocol and are called out below (`ConnectInfo`, and a
hook when a manifest is adopted). `store::Publisher`'s public API does not
change. `crates/index-format` does not change.

## What we validate against
BEP 3 (announce and scrape dictionaries), BEP 23 (compact peers), BEP 7
(`peers6`), and BEP 15 as amended 2016-11-06 (UDP, including the IPv6
stride). The BEP 15 text used is
`https://www.bittorrent.org/beps/bep_0015.html` (protocol id
`0x41727101980`; "trackers should accept the connection ID until two
minutes after it has been sent").

No tracker library is vendored. Tests speak the bytes themselves against
those layouts, on real TCP and UDP sockets to a started server. `aria2c`
is on PATH; act tries one announce through it as an independent check and
the report says whether that run happened. The acceptance does not depend
on aria2c.

## Listeners
HTTP announce and scrape are routes on the existing HTTP server
(`GET` and `POST` `/announce`, `GET` and `POST` `/scrape`). Parameters
come from the URL query string. A POST body is ignored. This keeps one
listener and matches the route plug-in. The public URL clients use is
**not** derived from the bind address.

UDP is one `UdpSocket` bound at `tracker.udp_addr`, spawned from
`app::start` and shut down by the same `watch` flag. Datagrams larger
than 2048 bytes are dropped with no reply.

`Config::new` (what tests use) binds UDP at `127.0.0.1:0`, same split as
`http_addr`. The CLI default is `0.0.0.0:6969` via `--tracker-udp`. One
socket, one family: an IPv6 tracker is `--tracker-udp '[::]:6969'`. Bind
failure fails `start`.

`axum::serve(listener, router)` does not insert `ConnectInfo` (axum 0.8
`Router`'s `IncomingStream` impl discards the peer address). `app::start`
switches to `into_make_service_with_connect_info::<SocketAddr>()` so
announce can see the TCP peer. No other route reads it.

## Announce URL and Torznab magnets
`tracker.announce_urls` (`--tracker-announce`, repeatable, default empty)
is the operator-supplied public announce URL list, for example
`http://index.example/announce` and `udp://index.example:6969`.

Magnet `tr` parameters resolve in this order:

1. If `torznab.trackers` is non-empty, magnets use that list, in order,
   and ignore `announce_urls`. `--torznab-tracker` still wins.
2. Otherwise magnets use `announce_urls`, in order.
3. If both are empty, magnets have no `tr`, which is today's behaviour.

The tracker answers on the bind address either way. Empty announce URLs
only mean magnets do not advertise it.

## Membership cost model
No new `index-format` API. A bloom or prefix filter built at adoption
would avoid the cold lookup, and it is not required to bound either
memory or the index work an attacker can force.

| Path | Index work |
|---|---|
| Announce or scrape for a swarm validated at the current generation, or for an extra-registered infohash | none |
| Repeat of an infohash in the negative cache for this generation | none |
| First sight of an infohash, or a swarm whose generation is stale | one `Index::get_by_infohash` on the blocking pool, and only if a membership token is available |

Tokens: a process-wide bucket of capacity `membership_per_sec` (default
32), refilled to that capacity once a second. `0` admits no lookups.
When no token is available the response is the failure `retry later`,
nothing is cached, and no peer is written. Steady index work from the
tracker is therefore at most 32 lookups a second. Each lookup may copy
and re-hash one or more 256 KiB chunks on a cold index cache (FACT 15);
it does not grow with the announce rate.

A separate process-wide bucket of `announce_per_sec` (default 8192,
capacity and per-second refill) admits every announce and scrape before
any table work. It stores no per-address state. Excess is `retry later`
with no state change. Invalid requests fail before either bucket.

Results of a lookup:

- A live record → create or refresh the swarm at the current generation.
  Drop any negative entry.
- No record, and the hash is not extra-registered → insert the negative
  cache and refuse with `unregistered torrent`. Do not create a swarm.
- `Index` returns an error → `retry later`. Do not negative-cache.

The negative cache holds at most `negative_cache` infohashes (default
65_536) for `negative_ttl` (default 600 seconds). At cap, the entry with
the earliest expiry is replaced. It is cleared, and the generation
counter incremented, only when a reload **adopts** a manifest. An
unchanged or refused reload does not. Entries are tagged with the
generation, so a stale entry misses even if the clear raced.

Two lookups for the same new hash may both spend a token. The swarm map
insert is serialized per shard, so the second becomes an update. That
race is bounded by the token rate.

## Reload
`reload_blocking`, after it stores a new snapshot, calls
`tracker.note_adopted()`:

- generation increments
- the negative cache is cleared
- existing swarms and the extra-registered set are left in place

A swarm validated at an older generation is not served and not refreshed
until a membership token re-checks it. The next announce or scrape that
needs that answer takes the token. If the infohash is still in the index
or is extra-registered, the swarm's generation becomes current and the
request proceeds. If it has left the index and is not extra-registered,
the swarm is dropped and the request is refused (`unregistered torrent`
on announce; scrape as below). If no token is available, the request is
`retry later` and the peer is not added or refreshed. Between the swap
and that re-check the swarm occupies a capped slot and is not handed out.

A hash that was negatively cached and then appears in the new snapshot
is asked again, because the cache was cleared.

## Extra infohashes
For the index-as-torrent swarm, which is not a row in the index:

```rust
impl AppState {
    /// Track `infohash` even though `Index` does not contain it.
    /// Idempotent. Survives manifest reloads. Not persisted.
    /// Bounded by `TrackerConfig::max_extra` (default 16).
    /// `Err(ExtraCapFull)` when the cap is full and `infohash` is new.
    pub fn register_tracked_infohash(
        &self,
        infohash: [u8; 20],
    ) -> Result<(), ExtraCapFull>;

    /// Drop an extra registration. Peers already in the swarm stay until
    /// the next announce or scrape re-checks membership. If the hash is
    /// not in the index, that request refuses and drops the swarm.
    pub fn unregister_tracked_infohash(&self, infohash: &[u8; 20]);

    /// Bound UDP address once `start` has bound the socket.
    pub fn tracker_udp_addr(&self) -> Option<std::net::SocketAddr>;
}
```

`ExtraCapFull` is a public unit struct, re-exported at
`index_server::ExtraCapFull`. Registration is checked before the index,
so an extra hash never spends a membership token. The set is a `HashSet`
capped at `max_extra`.

## Peer table
Sharded `std` mutexes keyed by the first byte of the infohash. No lock is
held across `spawn_blocking`. Poisoned locks recover with `into_inner`.

A peer is keyed by its 20-byte `peer_id` inside one swarm. The same
`peer_id` in another swarm is a different peer. A repeat announce replaces
the address and the counters in place and does not consume a new slot.

Stored per peer: address, `uploaded`, `downloaded`, `left` (all advisory),
`last_announce_ms`, whether `left == 0` (seeder), and whether a `completed`
event has already been counted. Scrape `downloaded` is the count of distinct
`peer_id`s that sent event `completed` since process start. A peer that
announces with `left == 0` without that event is a seeder and does not
increment `downloaded`. The count resets on restart.
`complete` / UDP seeders = seeders now. `incomplete` / UDP leechers = the
rest. Counts are the whole swarm, both address families. The peer **list**
is filtered by family on UDP and split into `peers` / `peers6` on HTTP.

Expiry: a peer whose `last_announce_ms` is older than `interval * 2`
seconds is dropped. Applied when that swarm is read or written, and by a
60-second sweep task. `interval` defaults to 1800, so the default lifetime
is 3600 seconds. A `stopped` event drops the peer immediately and does not
create a swarm that did not exist. `min_interval` (default 60) is only a
hint in the response; a faster announce is still accepted.

The test clock is `tracker::advance_test_clock(Duration)`, added to both
expiry and connection-id windows. It is a test hook, not a supported API.

### Caps and eviction
Defaults, all configurable on `TrackerConfig` (the CLI exposes interval,
max swarms, max peers, max peers per swarm; the rest are struct fields so
tests can shrink them):

| Cap | Default |
|---|---|
| swarms | 16_384 |
| peers per swarm | 50 |
| peers total | 65_536 |
| peers per IP | 64 |
| extra infohashes | 16 |
| negative cache | 65_536 |
| peers returned (`numwant`) | 50 |
| scrape hashes | 74 |

Memory at those caps, sizing each map entry generously (peer slot 384
bytes, swarm 384 bytes, negative entry 192 bytes, per-IP counter 64
bytes): peers ≤ 24 MiB, swarms ≤ 6 MiB, negative cache ≤ 12 MiB, per-IP
counters ≤ 4 MiB. **Under 64 MiB** of tracker state, plus the index
snapshot which this lane does not own. Nothing a client sends allocates
past these caps. The per-IP map never exceeds the peer cap because an
entry exists only while that address has a peer, and it is removed at
zero.

Eviction, only after membership has succeeded:

- Per swarm, a new `peer_id` at `max_peers_per_swarm` drops the peer with
  the oldest `last_announce_ms` (tie: lowest `peer_id`).
- A new peer at `max_peers_total` drops the globally oldest peer (tie:
  lowest infohash, then `peer_id`). An emptied swarm is removed.
- A new swarm at `max_swarms` drops the least recently active swarm
  (activity = its newest `last_announce_ms`; empty = 0; tie: lowest
  infohash) and that swarm's peers.
- A new IP at `max_peers_per_ip` is rejected with `retry later` and no
  insert. The per-IP cap is fairness, not the memory bound.
- `max_peers_total == 0` or `max_swarms == 0` refuses new peers with
  `retry later`.

### Addresses
The stored address is the source address of the request, with the port
from the request (the client's listen port, not the UDP source port).
The HTTP `ip` parameter and the UDP 32-bit IP field are ignored, always.

`tracker.trust_forwarded_for` (default **false**, `--tracker-trust-forwarded-for`)
applies to HTTP only. When true, the first entry of `X-Forwarded-For`
that parses as an IP is the stored address. The header is trusted
completely; turn it on only when the proxy is the only path to the
process. A missing or unparseable header falls back to the socket
address. UDP has no forwarded header.

An IPv4-mapped IPv6 source (`::ffff:a.b.c.d`) is stored as IPv4, and that
UDP reply uses the 6-byte stride. A literal reading of BEP 15 would use
the 18-byte stride because the packet's family is IPv6. Mapped addresses
are IPv4 hosts; answering them as IPv6 would put them in the wrong list.
Other IPv6 sources use the 18-byte stride. UDP lists only the family of
the reply. A dual-stack client announces twice (BEP 15); each reply
contains only that family. HTTP compact replies include both `peers` and
`peers6`.

Peer addresses are not written to tracing at any level, and no route
lists peers except the announce response for that swarm.

## HTTP (BEP 3 / 23 / 7)
Query values are percent-decoded (`+` is a space, as in
`application/x-www-form-urlencoded`). `info_hash` and `peer_id` are raw
20-byte strings, not 40 hex characters. Wrong length, missing `port`,
`port` outside 1..=65535, a non-integer counter, or an event other than
empty / `started` / `completed` / `stopped` is `invalid request`.

`compact` absent or `1` → compact peer strings. `compact=0` → a list of
dictionaries `{ip, peer id, port}` for both families. `numwant` absent or
negative → 50. `0` registers (except `stopped`) and returns no peers.
Above 50 is clamped to 50.

The announcing `peer_id` is omitted from the list it receives. Counts
include it.

Every response is HTTP 200, `content-type: application/octet-stream`, a
bencoded dictionary. Success keys, sorted: `complete`, `incomplete`,
`interval`, `min interval`, `peers`, and in compact mode `peers6`.
`interval` and `min interval` are the configured seconds (`interval`
clamped to 60..=86400 when the runtime is built; `min interval` clamped
to 1..=interval). Failure is a single key `failure reason` with one of:

| Text | When |
|---|---|
| `invalid request` | malformed parameters |
| `unregistered torrent` | not in the index, not extra-registered |
| `retry later` | rate or membership budget, per-IP cap, or zero capacity |

Scrape: repeated `info_hash` parameters, at most 74, order preserved.
More than 74, or none, is `invalid request`. The `files` dictionary's
keys are the raw 20-byte hashes that are mirrored or currently have a
live swarm. Unmirrored hashes are **omitted**. A mirrored hash with no
peers is present with zeros. Inner keys: `complete`, `downloaded`,
`incomplete`.

## UDP (BEP 15)
All integers are big-endian. Replies echo the transaction id. A datagram
that is too short to contain its action and transaction id is dropped.
Trailing bytes past the fields this BEP defines are ignored.

### Connection id
No per-client state. At `start`, 32 bytes are read from `/dev/urandom`.
The id is the first 8 bytes of HMAC-SHA1 (the `sha1` crate already in
the lock; HMAC is local) over

```
secret || address-bytes || port-be16 || bucket-be32 || family-tag
```

`bucket = unix_secs / 60`, using the test clock when advanced. The
address bytes and the port are the UDP source, not the announced listen
port. `family-tag` is `4` or `6` after IPv4-mapped normalization.

A presented id is accepted when it equals the MAC for the current
bucket, the previous bucket, or the one before that (buckets `t`, `t-1`,
`t-2`). An id issued at the end of a bucket stays valid for about 120
seconds; one issued at the opening of a bucket stays valid for at most
180 seconds. That meets "accept until two minutes after it has been
sent" without storing the clients. It is bound to the source address, so a captured id cannot
be replayed from elsewhere.

Connect (action 0) requires the magic `0x41727101980` and at least 16
bytes. Any other protocol id is dropped with no reply. The reply is 16
bytes: action 0, transaction id, connection id. Amplification is 1.

Announce (action 1) and scrape (action 2) with a missing, expired, or
wrong-address connection id get an error packet and no table change.
The message is exactly `Connection ID missmatch` (the spelling clients
already special-case). An unknown action with a valid connection id is
`invalid request`. An unknown action without one is the mismatch error,
so nothing is answered without a valid id.

### Announce and scrape packets
IPv4 announce request is the 98-byte BEP layout. `event` must be 0..=3
(none, completed, started, stopped). `num_want` of `-1` means 50. The
IP field is ignored. The reply is action, transaction id, interval,
leechers, seeders, then peers. IPv4 stride is 6. IPv6 stride is 18
(BEP 15, 2016-11-06): same action number, same request layout, the
request's IP field stays 32 bits and is ignored. At most 50 peers.
`20 + 18*50 = 920` bytes, under a hard cap of **1024** bytes on every
UDP reply, which is under 10× the 98-byte request.

Scrape is action 2, then `N` infohashes, `1 <= N <= 74`. A partial
trailing hash, or `N` outside that range, is `invalid request`. The
reply is one 12-byte slot per requested hash, in order: seeders,
completed, leechers. The reply is smaller than the request. An
unmirrored hash with no swarm is zeros, and no swarm is created. UDP
cannot omit a slot; HTTP scrape is what distinguishes "unknown" from
"empty" by omitting the key. Announce is the refusal both families
share.

Error packets are action 3, transaction id, and the message, truncated
so the datagram stays ≤ 256 bytes.

## Module and files
```
crates/index-server/src/tracker/
  mod.rs            TrackerConfig, TrackerArgs, Runtime, routes, spawn
  http.rs           announce and scrape
  udp.rs            BEP 15
  swarm.rs          tables, expiry, eviction
  membership.rs     tokens, negative cache, generation
  bencode.rs        encoder
  connid.rs         stateless connection ids
```

Edits outside that tree, all inside `crates/index-server`:

- `lib.rs`: `pub mod tracker`; re-export `ExtraCapFull`.
- `config.rs`: `pub tracker: TrackerConfig` with a default in `Config::new`.
- `cli.rs`: `#[command(flatten)] tracker: TrackerArgs` and `to_config`.
- `app.rs`: `.merge(crate::tracker::routes())`, the `ConnectInfo` service,
  and `crate::tracker::spawn(&cfg, state.clone(), rx.clone(), &mut tasks).await?`.
- `state.rs`: `Runtime` on `Inner` (as Torznab already is),
  `note_adopted()` after a successful store, the three methods above.
- `torznab.rs`: the magnet tracker slice uses the resolution order above.
  `magnet` itself is unchanged.

Dependency: `sha1 = "0.10"` on `index-server`. It is already in
`Cargo.lock`. No other crate is added. `wasm-bindgen` is not touched.

## Tests
`crates/index-server/tests/tracker.rs` starts the server the way
`tests/common/mod.rs` does, talks to `http_addr()` and
`tracker_udp_addr()`, and builds records with `index_server::testing`.
Clocks move with `advance_test_clock`. Caps shrink through `Config`.
Assertions cover: two HTTP peers see each other; two UDP peers see each
other after connect; scrape counts; expiry; `stopped`; an unmirrored
hash is refused and a repeat does not increase `Snapshot::source_reads`;
connection id required, address-bound, and expired; extra registration
and the cap; a tombstone on reload refuses the next announce; a hash
that enters on reload is no longer negative-cached; `X-Forwarded-For`
off and on; the `ip` parameter ignored; per-swarm eviction; UDP reply
length ≤ 1024; magnet `tr` resolution. A tracing subscriber on one
announce asserts the peer IP is absent.

The existing index-server tests stay green. They pick up an ephemeral
UDP socket from `Config::new` and send no announces.
