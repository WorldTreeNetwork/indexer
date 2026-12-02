# Steer residue: add-serve-tracker

## DECISION 7 (orchestrator) — 2026-12-01 — advise round 2 (R1, R3, R4, R6, R7)

Raised by `reviews/2026-12-01-advise-2.md`. A third contract pass is
authorized. The five open boxes are the only amend. Each is settled by
making the design simpler, not by adding rules. Recorded on root bead
`indexer-7kz`.

**R4 + R7, one peer model.** A peer entry is one endpoint: the source IP
of the announce plus the announced port, inside one swarm. An announce
registers only the address it arrived from. `ip=`, `ipv4=`, `ipv6=`, and
the BEP 15 IP field are ignored. A dual-stack client that announces on
both families has two entries. Each entry stores its `peer_id` and its
own last-announce time and expires on its own. An announce response omits
every entry in the swarm whose `peer_id` equals the announcer's, so the
announcer never receives itself in either family. Each entry charges
exactly one address, so the per-IP map never exceeds the peer cap and the
4 MiB line stands. Two-address accounting is deleted.

**R6, scrape is read-only.** Scrape never creates a swarm, never runs a
membership lookup, and never mutates the table. A hash with no existing
swarm (unknown, not mirrored, or mirrored with no peers) reports zeros.
Expired entries are left out of the counts at read time and are removed
only by announces and the sweeper. No reservation and no rollback.

**R3, no side generation.** A request loads one `Arc<Snapshot>` and takes
the generation from that snapshot (`Snapshot::sequence()`, the manifest
sequence). A request cannot pair one snapshot with another's generation.
The swarm table stores that sequence and compares it to the snapshot the
request loaded. Stale swarms and stale negative answers are dropped in
those terms, not by a counter beside the snapshot.

**R1, cost envelope.** `Index::find_by_infohash`
(`crates/index-format/src/index.rs:174-210`) allocates and decodes in
proportion to the 8-byte infohash prefix, not to full-hash matches. The
client cannot create prefix collisions. Expected prefix cohort at 129M
uniform entries is about `7×10⁻¹²`. Work is bounded anyway: at most 8
lookups in flight and 32 per second. A lookup that holds a permit keeps
its snapshot alive past a reload, including that snapshot's mapped packs
and chunk cache, until the lookup returns. At most 8, each for its own
lookup time. Retained memory is not "only pointers." No index-format
change.

To undo: restore a side generation counter, scrape membership, or
multi-endpoint peer rows. That reopens this review.
