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
one flattened CLI struct, one `.merge`, and one `spawn`. The extra edit
the protocol needs is `ConnectInfo` on the HTTP server, called out below.
Adopting a manifest already stores a new `Arc<Snapshot>`; the tracker
does not add a side counter or a cache clear on that path.
`store::Publisher`'s public API does not change. `crates/index-format`
does not change.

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
No new `index-format` API. A bloom filter is not required (DECISION 7).

`Index::get_by_infohash` calls `find_by_infohash`
(`crates/index-format/src/index.rs:174-210`). That function collects an
ordinal for every hash-block entry whose first 8 bytes equal the query
prefix, then decodes each of those records and keeps the ones whose full
20-byte infohash matches. Allocation and decoding follow the 8-byte
prefix cohort, not the full-hash hits. On a cold chunk cache the same
call also copies and re-hashes 256 KiB chunks (FACT 15).

The client chooses the query, not the bytes stored in the index, so it
cannot create prefix collisions. At 129 million uniform infohashes the
expected number of records that share one 8-byte prefix is
`129_000_000 / 2^64` ≈ `7×10⁻¹²`. A typical lookup therefore decodes no
record. The work is bounded anyway, whatever the index contains: at most
8 lookups in flight and at most 32 started per second. This crate does
not add a byte cap on the prefix vector, and it does not change
`index-format` to stop early. A bound that needs an index-format change
is a follow-up bead, not this contract.

| Path | Index work |
|---|---|
| Scrape, any hash | none. Scrape does not call the index |
| Announce for a swarm whose stored sequence equals the loaded snapshot's sequence, or for an extra-registered infohash | none |
| Announce for an infohash in the negative cache for that same sequence | none |
| First sight, or a swarm or negative entry whose sequence differs | one `get_by_infohash` on the blocking pool, and only if both a rate token and an in-flight permit are held |

Two gates, both process-wide, both on announce only, both refused with
`retry later` and **no state change** when they cannot be taken:

- Rate: bucket capacity `membership_per_sec` (default 32), refilled to
  that capacity once a second. `0` admits none.
- In flight: a semaphore of `membership_inflight` permits (default 8,
  clamp 0..=64). `0` admits none. There is **no queue**. `try_acquire`
  fails immediately.

A permit is owned by the task that runs the lookup and is released only
when that lookup returns, including when the HTTP handler has already
been dropped. Dropping the handler does not abort `spawn_blocking`, and
does not let in-flight lookups exceed the cap. A lookup that holds a
permit keeps the `Arc<Snapshot>` it loaded alive after a newer snapshot
is published. That includes the snapshot's mapped packs and its index
chunk cache, until the lookup returns. At most 8 lookups, each for the
length of its own lookup. This is not a claim that the retained memory
is only pointers.

Scrape never takes a token or a permit. It does not reserve, and it has
nothing to roll back.

An announce lookup's result is applied only under the table lock, and
only when the published snapshot's sequence is still the sequence of the
`Arc<Snapshot>` that lookup read, and, for a negative result, the
infohash is not extra-registered:

- Live record, sequence still the one read → the swarm's stored sequence
  becomes that sequence. Drop any negative entry for the hash.
- No record, not extra-registered, sequence unchanged → negative cache
  tagged with that sequence, refuse `unregistered torrent`. Do not create
  a swarm.
- Published sequence differs, or a negative result but the hash is now
  extra-registered → discard the result, `retry later`, no cache write.
- `Index` error → `retry later`, nothing cached.

The negative cache holds at most `negative_cache` infohashes (default
65_536, clamp 0..=1_000_000) for `negative_ttl` (default 600 seconds).
`0` stores nothing: every cold miss repeats the lookup, still under the
gates. At cap, the earliest expiry is replaced. Each entry stores the
snapshot sequence it was checked against. An entry is a hit only when
that sequence equals the sequence of the snapshot this announce loaded.
There is no cache-wide clear on reload.

An announce admits through a separate bucket of `announce_per_sec`
(default 8192, clamp 0..=100_000) before any table work. It stores no
per-address state. Excess is `retry later` with no state change.
Invalid requests fail before either bucket. Scrape does not use this
bucket.

## Reload
There is no generation counter beside the snapshot. A request loads
`Arc<Snapshot>` once, from `AppState::current()`, and the generation is
`Snapshot::sequence()` (the manifest sequence stored in that snapshot).
Reload already refuses a manifest whose sequence is not newer
(`state.rs`), so two adopted snapshots do not share a sequence. A
request cannot pair one snapshot with another's generation, because it
never reads the two from different places.

The swarm table stores that sequence on each swarm it has validated, and
the negative cache stores it on each refusal. Comparison is against the
sequence of the snapshot the request loaded:

- Equal → the swarm may be served and refreshed, or the negative answer
  may be reused. No index call.
- Different → the swarm is not served and not refreshed, and the negative
  answer is not a hit. The swarm keeps its capped slot until the
  re-check below. The stale negative entry is dropped when an announce
  for that infohash loads a snapshot with a different sequence, before
  the membership decision, and is not used.

The re-check is the one `get_by_infohash` on the loaded snapshot, under
the same gates. Still present, or extra-registered → the swarm's stored
sequence becomes the loaded snapshot's sequence and the swarm is served.
Absent, and not extra-registered → the swarm is dropped and the announce
is `unregistered torrent`. A negative answer for the loaded sequence is
stored only in that absent case.

Adopting a manifest stores the new `Arc<Snapshot>` and does nothing else
to the table. Swarms, negatives, and the extra set stay until an
announce compares sequences. An unchanged or refused reload does not
change the published snapshot, so nothing goes stale.

`register_tracked_infohash` inserts the extra and deletes any negative
entry for that hash under the table lock. `unregister_tracked_infohash`
removes the extra and marks the swarm stale for the published snapshot
(its stored sequence does not equal that snapshot's sequence) under the
same lock, so the next announce re-checks the index. An in-flight
negative apply that finds the hash now extra-registered discards itself.
A hash that was negative and then appears in a newly adopted snapshot is
asked again, because the old negative's sequence does not match.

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

    /// Drop an extra registration. Entries already in the swarm stay until
    /// the next announce re-checks membership. If the hash is not in the
    /// index, that announce refuses and drops the swarm.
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
One `std::sync::Mutex` around the whole table (swarms, peer entries,
per-IP counts, negative cache, extra set). No lock is held across
`spawn_blocking`. Poisoned locks recover with `into_inner`. Sharding is
not used: global caps cannot be check-then-act across shards (R5), and
the announce admission cap makes one lock enough.

A peer entry is one endpoint (DECISION 7): the source IP of the announce
and the announced listen port, inside one swarm. The same pair in another
swarm is a different entry. An announce registers only the address it
arrived from. A second announce of the same pair refreshes that entry.
A different address, including the other family of a dual-stack client,
is a second entry. Each entry stores the announcer's `peer_id`, that
announce's `left` (the seeder bit), the advisory up/down counters, and
its own `last_announce_ms`. Each entry counts as one toward
`max_peers_per_swarm` and `max_peers_total`, and charges exactly one
address in the per-IP map. `stopped` removes only the entry for the
address this announce arrived from. The other entry, if any, stays until
it expires, is stopped from its own address, or is evicted.

An announce response omits every entry in the swarm whose `peer_id`
equals the announcer's. The announcer therefore does not receive itself
in either family. Other clients still receive both entries. Counts
include the announcer's own entries.

`downloaded` is a saturating `u32` on the swarm. It increments by one
when an announce with event `completed` is **accepted** (that entry is
stored or refreshed). It is not a set of historical peer ids. A later
`completed` after `stopped`, expiry, or eviction increments it again.
Two accepted `completed` announces, including the two entries of a
dual-stack client, increment it twice. Evicting the swarm drops the
counter with it. The value saturates at `u32::MAX`. It resets on process
restart. An entry that never sent `completed` does not increment it (R2).
`complete` / UDP seeders = entries with `left` 0 that are not expired.
`incomplete` / UDP leechers = the other entries that are not expired.
The peer **list** is filtered by the entry's stored family on UDP and
split into `peers` / `peers6` on HTTP.

Expiry: an entry whose `last_announce_ms` is older than `interval * 2`
seconds is expired. Announces drop expired entries in the swarm they
touch, under the table lock, before admission. A 60-second sweeper takes
the same lock and drops expired entries in every swarm. Scrape does
neither: it leaves expired entries out of the counts and does not remove
them. `interval` defaults to 1800, so the default lifetime is 3600
seconds. A `stopped` event drops that one entry immediately and does not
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
| membership lookups in flight | 8 |

When the runtime is built, swarm and peer caps, the negative cache, and
`max_extra` clamp to `0..=1_000_000`. `interval` clamps to 60..=86400.
`min_interval` clamps to 1..=interval.

These are four different bounds. Do not add them into one number.

- **Resident tables**, at the defaults, sizing entries generously (peer
  entry 384 bytes, swarm 384, negative entry 192, per-IP counter 64).
  One entry charges one address, so per-IP counters ≤ peers total:
  `384 × 65_536 = 24 MiB` of entries, `384 × 16_384 = 6 MiB` of swarms,
  `192 × 65_536 = 12 MiB` of negative cache, `64 × 65_536 = 4 MiB` of
  per-IP counters. Sum **46 MiB**, under 64 MiB. The 4 MiB line is the
  per-IP map at one address per entry. There is no second address to
  count.
- **In flight:** at most 8 lookups. Each keeps the snapshot it loaded,
  including that snapshot's mapped packs and chunk cache, plus the
  prefix-ordinal vector and the records it decodes, until it returns.
  Not part of the 64 MiB, and not "only pointers."
- **Rate:** at most 32 lookups started per second, and 8192 announces
  admitted per second. Independent of residency. Scrape starts neither.
- **Index work:** one `get_by_infohash` per cold announce for a snapshot
  sequence, plus duplicate announces that both pass the gates before
  either applies. Scrape does none.

Nothing a client sends allocates past the resident caps. A zero cap is
defined: `max_peers_total`, `max_swarms`, `max_peers_per_swarm`, or
`max_peers_per_ip` of 0 stores no peer and the announce is `retry later`.
`negative_cache` of 0 stores no negatives. `max_extra` of 0 makes every
new registration `Err(ExtraCapFull)`.

Eviction and admission run under the single table lock, only after
membership has succeeded, and they finish before the lock is released
(counts move with the peers; a refusal rolls nothing back because the
mutation has not started):

- Per swarm, a new entry at `max_peers_per_swarm` drops the entry with
  the oldest `last_announce_ms` (tie: lowest `peer_id`, then lowest
  address).
- A new entry at `max_peers_total` drops the globally oldest entry (tie:
  lowest infohash, then lowest `peer_id`, then lowest address). An
  emptied swarm is removed, and its `downloaded` counter with it.
- A new swarm at `max_swarms` drops the least recently active swarm
  (activity = its newest entry announce; empty = 0; tie: lowest
  infohash).
- A new address at `max_peers_per_ip` is rejected with `retry later`
  **before** any eviction. The per-IP cap is fairness, not the memory
  bound. Refreshing the same (address, port) does not take a second
  charge. A different address is a new entry: if that address is at cap,
  the announce is `retry later` and every existing entry stays.
- Cap refusal never evicts. Eviction runs only when the peer or swarm
  cap, not the per-IP cap, is what would be exceeded, and the new entry
  is inserted in that same critical section.

### Addresses
The stored address is the source address of the request, with the port
from the request (the client's listen port, not the UDP source port).
The HTTP parameters `ip`, `ipv4`, and `ipv6`, and the BEP 15 IP field,
are ignored, always.

`tracker.trust_forwarded_for` (default **false**, `--tracker-trust-forwarded-for`)
applies to HTTP only. When true, the first entry of `X-Forwarded-For`
that parses as an IP is the stored address. The header is trusted
completely; turn it on only when the proxy is the only path to the
process. A missing or unparseable header falls back to the socket
address. UDP has no forwarded header.

An IPv4-mapped IPv6 source (`::ffff:a.b.c.d`) is how a dual-stack socket
reports an IPv4 peer. It is stored as one IPv4 entry, and a UDP reply to
that source uses the 6-byte stride. It is not an IPv6 entry. Any other
IPv6 source is one IPv6 entry and uses the 18-byte stride. UDP lists
only entries whose stored address matches the reply's family. HTTP
compact replies put IPv4 entries in `peers` and IPv6 entries in
`peers6`. Either list omits every entry whose `peer_id` equals the
announcer's. `numwant` caps the total entries returned, across both
lists, at 50.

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
Above 50 is clamped to 50. The cap is on entries returned, counting
`peers` and `peers6` together.

Every entry whose `peer_id` equals the announcer's is omitted from both
lists. Counts include those entries.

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

Scrape is read-only (DECISION 7). It never creates a swarm, never calls
the index, and never mutates the table: no reservation, no permit, no
rollback. Repeated `info_hash` parameters are deduped, first occurrence
kept, before the cap. More than 74 unique hashes, or none, is
`invalid request`. The `files` dictionary has one key per remaining
hash, the raw 20 bytes, sorted. A hash with no existing swarm — unknown,
not mirrored, or mirrored but never announced — is present with
`complete`, `downloaded`, and `incomplete` all zero. A hash with a swarm
reports that swarm's counts, leaving expired entries out and not
removing them. Inner keys: `complete`, `downloaded`, `incomplete`.

## UDP (BEP 15)
All integers are big-endian. Replies echo the transaction id. A datagram
that is too short to contain its action and transaction id is dropped.
Trailing bytes on connect and on announce, past the fields this BEP
defines, are ignored. A scrape whose payload after the 16-byte header
is not a positive multiple of 20 bytes is `invalid request` (a partial
trailing hash is not ignored). At most 74 hashes. UDP keeps one reply
slot per requested hash, in order, so a duplicated hash is repeated.
Scrape does not look up membership.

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
completed, leechers. The reply is smaller than the request. A hash with
no existing swarm is zeros, and no swarm is created. HTTP reports the
same zeros in `files` rather than omitting the key. Announce is what
refuses an unmirrored hash. Scrape does not.

Error packets are action 3, transaction id, and the message, truncated
so the datagram stays ≤ 256 bytes.

## Module and files
```
crates/index-server/src/tracker/
  mod.rs            TrackerConfig, TrackerArgs, Runtime, routes, spawn
  http.rs           announce and scrape
  udp.rs            BEP 15
  swarm.rs          tables, expiry, eviction
  membership.rs     tokens, negative cache, snapshot sequence
  bencode.rs        encoder
  connid.rs         stateless connection ids
```

Edits outside that tree, all inside `crates/index-server`:

- `lib.rs`: `pub mod tracker`; re-export `ExtraCapFull`.
- `config.rs`: `pub tracker: TrackerConfig` with a default in `Config::new`.
- `cli.rs`: `#[command(flatten)] tracker: TrackerArgs` and `to_config`.
- `app.rs`: `.merge(crate::tracker::routes())`, the `ConnectInfo` service,
  and `crate::tracker::spawn(&cfg, state.clone(), rx.clone(), &mut tasks).await?`.
- `state.rs`: `Runtime` on `Inner` (as Torznab already is) and the three
  methods above. No adopt hook: sequence already lives on the snapshot.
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
other after connect; one `peer_id` announced from IPv4 and from IPv6 is
two entries, a third client sees both, and the announcer's own response
omits both; scrape counts, including zeros for a hash with no swarm and
no table change; `completed` incrementing again after stop, expiry, and
eviction, and resetting when the swarm is evicted; an expired entry left
out of a scrape count and removed only by a later announce or the
sweeper; `stopped` removing only the entry it arrived from; an
unmirrored hash refused on announce without a second chunk read;
connection id required, address-bound, and expired; extra registration
and the cap; a paused lookup that spans a reload is not cached and the
announce is `retry later`; a tombstone on reload refuses the next
announce; a hash that enters on reload is no longer a negative hit;
`X-Forwarded-For` off and on; `ip` ignored; per-swarm eviction; two
cross-swarm announces at `max_peers_total` 1 leave one entry; a full
per-IP cap refuses without evicting; UDP reply length ≤ 1024; query
strings over 4096 bytes, a bad percent escape, a repeated singleton, and
a partial UDP scrape hash are `invalid request`; magnet `tr` resolution.
A tracing subscriber on one announce asserts the peer IP is absent.

The existing index-server tests stay green. They pick up an ephemeral
UDP socket from `Config::new` and send no announces.
