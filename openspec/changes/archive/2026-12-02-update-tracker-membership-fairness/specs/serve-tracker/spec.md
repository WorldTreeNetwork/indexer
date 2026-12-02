## MODIFIED Requirements

### Requirement: Membership stays off the hot path
<!-- base: 8cd0f7ddc1bc047c34d9f47fd79a275c292ee43e openspec/specs/serve-tracker/spec.md -->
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

The membership source SHALL be the socket address of the request after
an IPv4-mapped IPv6 address is stored as IPv4. The tracker SHALL NOT
use `X-Forwarded-For`, the parameters `ip`, `ipv4`, or `ipv6`, or the
UDP IP field as that source, including when `trust_forwarded_for`
stores a different address as the peer entry. An IPv4 source SHALL be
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
bucket. Every client that arrives on one socket SHALL share that
socket's bucket. That includes every client behind one HTTP proxy,
including when `trust_forwarded_for` stores a different peer address
for each of them. Two addresses in one IPv6 /64 share a bucket the same
way. The promise that one address's flood does not refuse another's
first mirrored announce applies only when the two sockets have distinct
membership keys, separate buckets, the global bucket and the announce
bucket both still have tokens, and an in-flight permit is free after
the flood's admitted lookups have finished. It does not apply to two
sockets that share a /64, an overflow bucket, or a proxy socket, and it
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
- GIVEN trust-forwarded-for is on and two announces come from the same socket
- WHEN their `X-Forwarded-For` values differ
- THEN they draw the same per-source bucket
- AND a third announce from a different socket does not draw that bucket

#### Scenario: one IPv6 /64 is one source
- GIVEN two IPv6 addresses that share the first 64 bits, and a third whose prefix differs
- WHEN each would open a membership bucket
- THEN the first two share a bucket and the third does not

#### Scenario: the source map stops at the cap
- GIVEN `membership_source_cap` is 2 and the refill window has not elapsed
- WHEN four distinct IPv4 addresses each announce an unknown infohash
- THEN at most two sources are remembered
- AND the third and fourth share one bucket, so emptying it refuses both
