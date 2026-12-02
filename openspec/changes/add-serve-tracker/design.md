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
No new `index-format` API. A bloom filter is not required. The review
(R1) agrees. What the rate bucket does **not** bound is how many lookups
are inside `spawn_blocking` at once, or the temporary `Vec` those
lookups build. Those are pinned separately below.

`Index::get_by_infohash` (`crates/index-format/src/index.rs`) calls
`find_by_infohash`, which walks every segment's infohash blocks for the
8-byte prefix, materializes **every** visible record with that full
hash, shadow-checks each, and sorts. It is not a single-record probe.
On a cold chunk cache it also copies and re-hashes 256 KiB chunks
(FACT 15). Temporary memory for one call is proportional to the number
of records that share that infohash, not to the 129M rows. The format
allows many records to share one hash; this crate does not add a byte
cap on that `Vec`, and it does not change `index-format` to stop at the
first match. The bound is concurrency.

| Path | Index work |
|---|---|
| Announce or scrape for a swarm whose `validated_generation` equals the sampled generation, or for an extra-registered infohash | none |
| Repeat of an infohash in the negative cache for that same generation | none |
| First sight, or a stale swarm | one `get_by_infohash` on the blocking pool, and only if both a rate token and an in-flight permit are held |

Two gates, both process-wide, both refused with `retry later` and **no
state change** when they cannot be taken:

- Rate: bucket capacity `membership_per_sec` (default 32), refilled to
  that capacity once a second. `0` admits none.
- In flight: a semaphore of `membership_inflight` permits (default 8,
  clamp 0..=64). `0` admits none. There is **no queue**. `try_acquire`
  fails immediately.

A permit is owned by the task that runs the lookup and is released only
when that lookup returns, including when the HTTP handler has already
been dropped. Dropping the handler does not abort `spawn_blocking`.
At most 8 lookups therefore run after their clients disconnect, and
each holds an `Arc` to the snapshot it sampled (the snapshot the server
already owns, not a copy) until it finishes. That resident cost is
outside the 64 MiB table: 8 shared snapshot pointers plus 8 temporary
match vectors.

A scrape does not fan out. It counts the cold hashes under the table
lock, then reserves one rate token per cold hash and **one** in-flight
permit (the lookups run sequentially). If either reservation fails, it
releases what it took and returns `retry later` with no cache write and
no swarm write. If any call returns an `Index` error, the task discards
every result from that scrape and the handler returns `retry later`
without applying cache or swarm updates.

Results are applied only under the table lock, and only if the sampled
generation is still current **and** the infohash is not extra-registered
when the result is negative:

- Live record, generation unchanged → swarm `validated_generation` becomes
  that generation. Drop any negative entry.
- No record, not extra-registered, generation unchanged → negative cache,
  refuse `unregistered torrent`. Do not create a swarm.
- Generation changed, or a negative result but the hash is now
  extra-registered → discard the result, `retry later`, no cache write.
- `Index` error → `retry later`, nothing cached.

The negative cache holds at most `negative_cache` infohashes (default
65_536, clamp 0..=1_000_000) for `negative_ttl` (default 600 seconds).
`0` stores nothing: every cold miss repeats the lookup, still under the
gates. At cap, the earliest expiry is replaced. Entries store the
generation they were checked against. The cache is cleared when a
reload commits (below). An unchanged or refused reload does not.

An announce admits through a separate bucket of `announce_per_sec`
(default 8192, clamp 0..=100_000) before any table work. It stores no
per-address state. Excess is `retry later` with no state change.
Invalid requests fail before either bucket.

## Reload and the generation pair
Generation is not a counter bumped beside the snapshot. `reload_blocking`
holds `reload_lock` and, only after a snapshot has been stored in the
`ArcSwap`, does `generation.fetch_add(1, Release)`, then clears the
negative cache. Swarms and the extra set stay. Order is store, then
increment. The reverse order is forbidden: it would let a lookup of the
old snapshot be stamped with the new generation.

A request samples `let g = generation.load(Acquire); let snap = current();`.
The acquire sees the snapshot store that happened-before the increment
that produced `g`, so `snap` is that generation's snapshot or a newer
one whose increment has not landed. A result is stamped with the `g` it
sampled. If `snap` was already newer, the stamp is stale as soon as the
next increment lands, and the next request rechecks. A result is never
stamped newer than the snapshot it read.

Applying a finished lookup (positive or negative) under the table lock
requires `generation` still equal to the sampled `g`. Otherwise the
result is discarded and the request is `retry later`. A swarm whose
`validated_generation` is not the sampled `g` is not served and not
refreshed until that re-check. Between the swap and the re-check it
occupies a capped slot and is not handed out.

`register_tracked_infohash` inserts the extra and deletes any negative
entry for that hash under the same lock the lookup's apply step uses.
`unregister_tracked_infohash` removes the extra and sets the swarm's
`validated_generation` to stale (not equal to the current generation)
under that lock, so the next announce re-checks the index. An in-flight
negative apply that finds the hash now extra-registered discards itself.

A hash that was negative and then appears in a newly adopted snapshot
is asked again, because the clear dropped the entry and the generation
moved.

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
One `std::sync::Mutex` around the whole table (swarms, peers, per-IP
counts, negative cache, extra set). No lock is held across
`spawn_blocking`. Poisoned locks recover with `into_inner`. Sharding is
not used: global caps cannot be check-then-act across shards (R5), and
the announce admission cap makes one lock enough.

A peer is keyed by its 20-byte `peer_id` inside one swarm. The same
`peer_id` in another swarm is a different peer. One peer holds **at most
two endpoints**, one IPv4 and one IPv6 (R4). An announce updates only
the endpoint of its family and does not remove the other. That peer
counts as **one** toward `max_peers_per_swarm` and `max_peers_total`,
and as one per-IP charge **per distinct endpoint address**. `stopped`
removes the whole peer (both endpoints). Expiry is per endpoint; a peer
with no endpoints left is removed. The seeder bit and the advisory
counters live on the peer and follow the latest announce, not one
endpoint.

Self-exclusion omits the endpoint of the announcing `peer_id` in the
family of this reply. The other family's endpoint of that same `peer_id`
is still listed, so a dual-stack peer stays reachable on the family it
is not currently refreshing.

Scrape `downloaded` is a `u32` on the swarm. It increments by one when
an announce with event `completed` is **accepted** (the peer is stored
or refreshed). It is not a set of historical peer ids. A later
`completed` after `stopped`, expiry, or eviction increments it again.
Evicting the swarm drops the counter with it. The value saturates at
`u32::MAX`. It resets on process restart. A seeder that never sent
`completed` does not increment it. This is weaker than "distinct since
process start", and it is the bound that fits in the peer table (R2).
`complete` / UDP seeders = seeders now. `incomplete` / UDP leechers = the
rest. Counts are the whole swarm, both address families. The peer **list**
is filtered by family on UDP and split into `peers` / `peers6` on HTTP.

Expiry: an endpoint whose `last_announce_ms` is older than `interval * 2`
seconds is dropped. Applied when that swarm is read or written, under the
table lock, and by a 60-second sweep that takes the same lock. `interval`
defaults to 1800, so the default lifetime is 3600 seconds. A `stopped`
event drops the peer immediately and does not create a swarm that did not
exist. `min_interval` (default 60) is only a hint in the response; a faster
announce is still accepted.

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
| membership lookups in flight | 8 |

When the runtime is built, swarm and peer caps, the negative cache, and
`max_extra` clamp to `0..=1_000_000`. `interval` clamps to 60..=86400.
`min_interval` clamps to 1..=interval.

These are four different bounds. Do not add them into one number.

- **Resident tables**, at the defaults, sizing entries generously (peer
  slot 384 bytes, swarm 384, negative entry 192, per-IP counter 64):
  peers ≤ 24 MiB, swarms ≤ 6 MiB, negative cache ≤ 12 MiB, per-IP
  counters ≤ 4 MiB. **Under 64 MiB** of tracker tables. The per-IP map
  never exceeds the peer cap: an entry exists only while that address
  has an endpoint, and it is removed at zero.
- **In flight:** at most 8 lookups, each a shared snapshot pointer plus
  a temporary match `Vec`. Not part of the 64 MiB.
- **Rate:** at most 32 lookups started per second, and 8192 announces
  admitted per second. Independent of residency.
- **Index work:** one `get_by_infohash` per cold hash per generation,
  plus duplicates that both pass the gates before either applies.

Nothing a client sends allocates past the resident caps. A zero cap is
defined: `max_peers_total`, `max_swarms`, `max_peers_per_swarm`, or
`max_peers_per_ip` of 0 stores no peer and the announce is `retry later`.
`negative_cache` of 0 stores no negatives. `max_extra` of 0 makes every
new registration `Err(ExtraCapFull)`.

Eviction and admission run under the single table lock, only after
membership has succeeded, and they finish before the lock is released
(counts move with the peers; a refusal rolls nothing back because the
mutation has not started):

- Per swarm, a new `peer_id` at `max_peers_per_swarm` drops the peer with
  the oldest endpoint `last_announce_ms` (tie: lowest `peer_id`).
- A new peer at `max_peers_total` drops the globally oldest peer (tie:
  lowest infohash, then `peer_id`). An emptied swarm is removed, and its
  `downloaded` counter with it.
- A new swarm at `max_swarms` drops the least recently active swarm
  (activity = its newest endpoint announce; empty = 0; tie: lowest
  infohash).
- A new address at `max_peers_per_ip` is rejected with `retry later`
  **before** any eviction. The per-IP cap is fairness, not the memory
  bound. Replacing an endpoint's address decrements the old IP and
  charges the new one in the same critical section. If the new address
  is at cap, the announce is `retry later` and the old endpoint stays.
- Cap refusal never evicts. Eviction runs only when the peer or swarm
  cap, not the per-IP cap, is what would be exceeded, and the new peer
  is inserted in that same critical section.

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

An IPv4-mapped IPv6 source (`::ffff:a.b.c.d`) is how a dual-stack socket
reports an IPv4 peer. It is stored as IPv4, and that UDP reply uses the
6-byte stride. It is not treated as an IPv6 wire address. Other IPv6
sources use the 18-byte stride. UDP lists only the family of the reply,
including the other endpoint of a dual-stack `peer_id` when that
endpoint's family matches the reply. HTTP compact replies include both
`peers` and `peers6`.

Peer addresses are not written to tracing at any level, and no route
lists peers except the announce response for that swarm.

## HTTP (BEP 3 / 23 / 7)
The query string is at most 4096 bytes; a longer one is `invalid request`
and is not decoded. The body is ignored. `+` is a space. A `%` not
followed by two hex digits is `invalid request`. `info_hash` and
`peer_id` are raw 20-byte strings, not 40 hex characters.

Announce requires exactly one `info_hash`, one `peer_id`, one `port`
(1..=65535), and one each of `uploaded`, `downloaded`, and `left`. Those
three counters are unsigned decimals that fit in `u64`; missing, a sign,
or overflow is `invalid request`. A repeated singleton (`peer_id`,
`port`, `uploaded`, `downloaded`, `left`, `event`, `compact`, `numwant`,
`ip`, and on announce `info_hash`) is `invalid request`. `event` may be
absent (none) or `started` / `completed` / `stopped`. `compact` may be
absent, `0`, or `1`.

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

Scrape: repeated `info_hash` parameters. Identical hashes are deduped,
first occurrence kept, before the cap. More than 74 unique hashes, or
none, is `invalid request`. The `files` dictionary's keys are the raw
20-byte hashes that are mirrored or currently have a live swarm, sorted
by those bytes. Unmirrored hashes are **omitted**. A mirrored hash with
no peers is present with zeros. Inner keys: `complete`, `downloaded`,
`incomplete`. A budget or permit miss on a multi-hash scrape happens
before any lookup and writes nothing (see the cost model).

## UDP (BEP 15)
All integers are big-endian. Replies echo the transaction id. A datagram
that is too short to contain its action and transaction id is dropped.
Trailing bytes on connect and on announce, past the fields this BEP
defines, are ignored. A scrape whose payload after the 16-byte header
is not a positive multiple of 20 bytes is `invalid request` (a partial
trailing hash is not ignored). At most 74 hashes. UDP keeps one reply
slot per requested hash, in order, so a duplicated hash is repeated;
membership work still runs once per unique hash.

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
`TEST_MEMBERSHIP_DELAY_MS` holds a lookup so a second cold announce hits
the in-flight cap, and `test_pause_membership` blocks the apply step so
a test can reload, register, or unregister before the result lands.
Assertions cover: two HTTP peers see each other; two UDP peers see each
other after connect; one `peer_id` announced on IPv4 and IPv6 keeps both
endpoints; scrape counts; `completed` incrementing again after stop,
expiry, and eviction, and resetting when the swarm is evicted; expiry;
`stopped`; an unmirrored hash refused without a second chunk read;
connection id required, address-bound, and expired; extra registration
and the cap; a paused lookup whose generation moves is not cached; a
tombstone on reload refuses the next announce; a hash that enters on
reload is no longer negative-cached; `X-Forwarded-For` off and on; the
`ip` parameter ignored; per-swarm eviction; two cross-swarm announces
at `max_peers_total` 1 leave one peer; a full per-IP cap refuses without
evicting; UDP reply length ≤ 1024; query strings over 4096 bytes, a bad
percent escape, a repeated singleton, and a partial UDP scrape hash are
`invalid request`; a scrape that cannot reserve every cold token writes
nothing; magnet `tr` resolution. A tracing subscriber on one announce
asserts the peer IP is absent.

The existing index-server tests stay green. They pick up an ephemeral
UDP socket from `Config::new` and send no announces.
