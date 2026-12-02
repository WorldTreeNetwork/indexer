# Design: update-tracker-membership-fairness

## Decision
IPv6 membership sources are one bucket per /64. IPv4 sources, including
an IPv4-mapped IPv6 socket, are one bucket per address. The key is the
socket address after that mapping. It is not the peer address stored
when `trust_forwarded_for` is on.

A /64 is the prefix one host usually owns (SLAAC, privacy addresses).
Per-address IPv6 would let that host mint a new bucket for every
interface identifier. Per-/64 makes one host one source. Hosts that
share a /64 share a bucket; that is the cost of the choice, and it is
the same shape as several clients behind one IPv4 NAT. IPv4 stays a
single address. A /24 would punish a campus for one speaker.

To undo: key IPv6 on the full address. That reopens this review.

## Admission
`Gates::try_lookup` takes three things or none of them:

1. A token from the source bucket (default 32 per second).
2. A token from the global bucket (default 256 per second).
3. One permit from the existing in-flight semaphore (default 8, no queue).

The source check is first. An empty source bucket returns `retry later`
and does not take a global token or a permit. The global check is
second, so a source that still has tokens does not burn them when the
global window is already empty. Both buckets are the existing refill:
capacity tokens, restored to full when a second has passed since that
bucket's last refill. They are not a smooth rate.

The source key is computed in the HTTP and UDP handlers from the socket
(`ConnectInfo` / the UDP source), using the same IPv4-mapped fold as
`connid::normalize`. `AnnounceIn.ip` stays the peer-table address and
can still follow `X-Forwarded-For` when that flag is on. The membership
budget does not read it. A client that can set the header cannot mint
buckets.

Per-source rate is clamped down to the global rate. The default 32 is
below 256, so one source's full window leaves global tokens. An operator
who sets them equal accepts that one source can empty the window. Both
fields stay on `TrackerConfig`, as `membership_per_sec` already does.
No new CLI flag. `TrackerArgs::to_config` keeps `..Default`.

The in-flight cap stays one semaphore. The existing "no queue" scenario
is one client holding all 8 permits; this change does not split that.
While those permits are held, another source's cold announce is
`retry later` for the length of the lookup. Once the flooding source's
own bucket is empty, further announces from it do not take permits, so
the other source proceeds on the next free permit and a remaining
global token.

## Why the global default moves from 32 to 256
FACT 32: uniform infohash lookups held 960/s at 4.02 of 8 cores (p99
20 ms) and collapsed at 1920/s (p99 2617 ms, 7.88 cores). That path is
`Index::get_by_infohash`, the call a cold announce makes. Bead
`indexer-z7x`: each cache miss re-hashes a 256 KiB chunk. Random unknown
infohashes miss. At the measured ~4.2 ms of core per lookup, 256/s is
about one core. 960/s was the lookup path alone, already half the
machine, and membership competes with serving. 256/s is the headroom
that lets many honest clients open cold swarms, without sitting on the
collapse point.

32/s is not kept as the global ceiling. It is far under the measured
path, and almost every infohash is cold, so a global cap of 32
first-announces per second is the product limit as well as the abuse
limit. The per-source default stays 32/s. That is the burst one socket
already had, and the load harness warms 32 cold infohashes from one
socket before it measures. Each warmup retry window is shorter than a
refill, so a smaller per-source burst fails that profile. 32 is still
an eighth of 256, so one source cannot empty the global window. A
distributed flood of many addresses can spend the new 256/s instead of
32/s. That is the residual below, accepted because 256/s stays near one
core even when every lookup is a miss of the measured cost.

## Memory
DECISION 8 requires reclaim. The review question was whether this
rule is correct and whether the sweep is bounded, not whether to reclaim.
astra-arch-review accepted it in reviews/2026-12-02-advise-r3.md.

Remembered sources live in one map, capped by `membership_source_cap`
(default 4096). The map length never exceeds the cap. There is no LRU
and no "oldest key" eviction. A bucket is removed only when it holds no
deficit.

`Bucket::available(now)` returns `capacity` when `last_refill_ms` is
`u64::MAX` or `now - last_refill_ms >= 1000`. Otherwise it returns the
stored `tokens`. A new bucket is the first case. A map entry is inserted
only after a successful take, so it starts inside a window with
`tokens = capacity - 1`. It holds a deficit while `available(now) < capacity`.
After the window, `available` returns `capacity` even though `tokens`
still shows the old deficit until the next `try_take`. That next take
sets `tokens = capacity` and then subtracts. A new bucket's first take
does the same subtraction from `capacity`. The kept bucket then aligns
`last_refill_ms` down to the window boundary (`last + steps * 1000`).
A new bucket anchors `last_refill_ms` to `now`, so its next refill is
at `now + 1000`, which is not earlier than the kept bucket's next
boundary. Removing a no-deficit entry therefore does not grant more
tokens on this take and does not bring the next refill forward.

Removing an entry that still holds a deficit would. The fresh bucket
would grant `capacity` where the kept one would grant the remaining
`tokens`. Those entries stay.

When a new key arrives and `sources.len() >= cap` (the length never
exceeds the cap, so this is the full map):

1. If no sweep has run, or `now - last_reclaim_ms >= 1000`, walk the
   map once, drop every entry with `available(now) == capacity`, and set
   `last_reclaim_ms = now`. The walk visits at most `cap` entries.
2. Otherwise do not walk the map.
3. If `len < cap` after that, insert a new bucket for this key.
4. Otherwise this key uses the one overflow bucket and is not inserted.

The sweep does not take a token or a permit. It runs before the
source-availability check, so a refusal does not depend on a stale
"map full" answer, and it does not spend a global token when the
source is still refused. One cold announce pays for at most one such
walk, and only when the previous walk is at least one refill window
old. Every other announce at the cap in that window is a map lookup
plus the overflow bucket.

After the sweep, overflow means every remaining entry held a deficit at
that instant. At the default that is 4096 sources that each spent a
token inside one window: a distributed flood, not ordinary turnover.
A source that refills after the sweep keeps its slot until the next
sweep, which is at most one window later. Idle sources do not stick
until process exit.

Payload per entry is the key (an IPv4 address, or 8 bytes of IPv6
prefix) plus a bucket (`u32` capacity, `u32` tokens, `u64` last refill),
at most 64 bytes. Default payload, including the overflow bucket, is
`(4096 + 1) * 64 = 262208` bytes. Hash-map allocator slack is extra and
does not grow with the number of addresses beyond the cap. The tested
bound is the length cap plus that payload ceiling. The sweep timestamp
is one `u64` on the gate, not an entry.

## What a distributed flood can still do
Many distinct IPv4 addresses, or many IPv6 /64s, can each spend the
per-source rate until the global bucket is empty. Every cold announce
is then `retry later` until the next global refill, including a mirrored
infohash from an address that still has its own tokens. Filling the
4096 remembered slots does not raise that global ceiling. One host with
one /64 cannot do this by changing its interface identifier.

Overflow is the path only after a reclaim sweep still finds the map at
the cap. That is every remembered source holding a deficit in one
window. Those new sockets then share the per-source rate (default 32
cold lookups per second) until the next sweep. One of them can spend
that allowance so the others are `retry later` while global tokens
remain. A source kept because it still holds a deficit is still
isolated from that overflow bucket. When the window passes, the next
new source reclaims the idle entries and gets its own bucket. Filling
4096 slots is not a permanent state an attacker reaches once with a
/52 and then keeps.

One source can still occupy all 8 in-flight permits for the duration
of those lookups. That refusal does not spend the waiting source's
token or a global token. The fairness promise also does not cover two
clients that share a socket. Every client behind one HTTP proxy is one
membership source, including when `trust_forwarded_for` stores a
different peer address for each of them. Two addresses in one /64 are
one source for the same reason. The promise holds for two sockets with
distinct keys and separate buckets, while the global bucket and the
announce bucket still have tokens and an in-flight permit is free.

## Unchanged
Negative cache size, TTL, and insertion. Scrape does not look up.
Extra-registered hashes do not spend a membership token. A swarm whose
stored sequence matches the loaded snapshot does not look up. A dropped
HTTP request does not abort a lookup that already holds a permit, and
that lookup keeps its snapshot until it returns.
