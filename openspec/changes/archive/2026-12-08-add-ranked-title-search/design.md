# Design: add-ranked-title-search

Author: Opus 5.5 (session driver). Amended after Astra round 1
(`reviews/2026-12-06-advise.md`, R1-A to R1-E) and round 2
(`reviews/2026-12-06-advise-r2.md`, R2-A, R2-B). Evidence:
`docs/spikes/title-index-at-scale/finding.md` (tantivy 0.27.0, real
production records, manifest sequence 2).

## Decisions

1. **Engine.** Tantivy 0.27, embedded in `index-server`, in a new module
   `crates/index-server/src/ranked/`. No other crate depends on it.
2. **Where it lives.** `<data>/search/` by default, overridable with
   `--search-dir`. It is derived state: deleting it is always safe and
   causes a rebuild. It is not a pack and is not covered by the
   publisher lock. Each index generation is a directory
   `<search-dir>/g-<n>/` with a monotonically increasing `n`. There is
   no separate pointer or lineage file (R1-A): the only durable state is
   Tantivy's own commit.
3. **Pairing lives in the commit (R1-A).** Every Tantivy commit carries a
   JSON payload, written atomically with that commit's `meta.json`:
   `{format, manifest_id, sequence, publisher, chunk_size, segments:
   [[seq, descriptor_hash], ...]}`. `format` names the schema and
   analyzer version. Two separate eligibility rules (R2-A):
   - **Update eligibility** (at startup and before every job decides how
     to update): `format`, `publisher` and `chunk_size` must equal the
     build's and the served manifest's (this also rejects an index from
     another data directory or publisher). Then `manifest_id` equal to
     the served manifest is **paired**; every `[seq, descriptor_hash]`
     still listed identically, with every other served segment at a
     higher seq, is an **append ancestor**, caught up in place; anything
     else, or a missing or unparsable payload, is **not updatable** and
     the next job is a full rebuild into a new generation.
   - **Serving eligibility** (while running): a reader that was validated
     and published keeps answering, under decision 7's stale-membership
     rules, until a successor reader is published, even after an
     adoption makes its generation not updatable. Being not updatable
     never unpublishes a reader.
   - **After a restart** only a paired or append-ancestor generation is
     opened. A generation that is not updatable is deleted at startup and
     `/v1/search` answers by scan until the rebuild publishes
     (conservative; no stale reader survives a restart).
   Durability: a commit is either fully visible with its payload or not
   at all. Tantivy 0.27's `atomic_write` syncs the temporary file before
   the rename but not the directory after it (verified by the round 2
   reader in `src/directory/mmap_directory/mod.rs`), so after every
   commit the indexer fsyncs the generation directory; a sync failure
   fails the job before anything is published. A generation with no
   commit carrying a payload is incomplete and is deleted at startup.
   At startup the newest update-eligible generation is chosen and every
   other generation is deleted (nothing uses them yet). A rebuild
   commits exactly once, at the end, so a crash mid-rebuild leaves an
   incomplete generation that is deleted.
4. **Schema.** `title`: text, lowercase + English stemmer, positions and
   frequencies. `ident`: text, the identifier split on `_ - .` and
   lowercased (weight 0.5 relative to title). `id`: raw, stored, indexed
   (exact deletes and hydration). `mediatype`: raw string fast field
   (empty becomes `unclassified`). `collections`: multi raw, indexed.
   `seq`: u64 fast (source segment).
5. **Query.** The user's `q` goes through the same analyzer; each term
   must match in `title` or `ident`, scored BM25. No terms after
   analysis → no records, total 0. One pass collects the top
   `offset+limit` by score (ties by `id` ascending) and a terms
   aggregation over `mediatype` for every match. With a `type` filter,
   the filter is a term clause in the query and a second, unfiltered
   aggregation supplies `counts`; `total` is the filtered match count.
6. **Deep pages are bounded (R1-D).** `offset` and `limit` are parsed as
   `u64`; `offset + limit` uses checked arithmetic. When it exceeds
   `--search-max-depth` (default 10,000), the server answers 200 with no
   records, the exact `total` and `counts`, and `truncated: "depth"`,
   without collecting any top documents. Retained hits per request are
   therefore bounded by the configured depth (10,000 by default)
   regardless of how common the query is; an overflowing `offset +
   limit` counts as exceeding it.
7. **Editions per request (R1-B, R1-C).** One `ArcSwap<Edition>` replaces
   the separate snapshot swap for search purposes:
   `Edition { snapshot: Arc<Snapshot>, ranked: Option<Arc<RankedReader>> }`,
   where `RankedReader` holds one immutable Tantivy `Searcher` (reader
   built with `ReloadPolicy::Manual`) and the `sequence` it reflects.
   A request loads the `Edition` once, before admission, and uses only
   that pair to the end, queued or not. Publishing is compose-and-store
   under a small mutex that is never held during index work:
   - manifest adoption stores `{new snapshot, current ranked}`;
   - the indexer stores `{current snapshot, new ranked}` only if the new
     reader's sequence is greater than the current reader's and not
     greater than the current snapshot's sequence.
   So in every edition `ranked.sequence <= snapshot.sequence`, and a
   published reader never regresses.
   **Stale membership.** When `ranked.sequence < snapshot.sequence`,
   which records match, `total` and `counts` are those of edition
   `ranked.sequence` and the response says so (`search_sequence`). Each
   page hit is hydrated from the request's snapshot: a hit the snapshot
   no longer holds is dropped; with a `type` filter, a hit whose current
   mediatype differs from `type` is dropped; otherwise the record is
   returned with its current fields, even if its title changed. Pages
   are not refilled, so a stale page can be short. Records added since
   `ranked.sequence` are not found until the index catches up.
   Exact lookups use the snapshot only and set `ranked: false`,
   `search_sequence: null`.
8. **Admission and budget (R1-E).** A ranked search takes the same owned
   permit from the shared Torznab/JSON semaphore, with the same bounded
   queue and `busy` answer. The permit moves into one `spawn_blocking`
   closure that does scoring, both aggregations and hydration, and is
   released when that closure returns, even if the client went away (as
   `torznab.rs` does today). Tantivy's search executor threads only
   score and aggregate; they never touch packs. Hydration runs
   sequentially on the closure's thread inside one `with_chunk_budget`
   scope (the budget is thread-local), so every pack miss counts against
   the request's budget. Budget exhausted → no records, `truncated:
   "budget"`, partial records discarded. A lookup or decode error is a
   500 JSON error, never a silently dropped hit; only `Ok(None)` means
   "no longer held".
9. **Lifecycle (R1-B).** One background indexer task runs one job at a
   time. A job's target is a pinned `Arc<Snapshot>`. Manifest adoption
   only stores the new edition and sends the new snapshot on a `watch`
   channel; it never waits on the indexer, its writer, warm-up or any
   lock those hold. Startup serves the scan immediately; opening and
   warming an existing generation is itself an indexer job.
   - *Paired generation:* open with manual reload, warm, publish.
   - *Append ancestor:* in place, for each new segment in seq order, for
     each entry: delete the `id` term; for a record, add its document.
     At each segment boundary the job checks the `watch` channel. If the
     newest snapshot is still an append of this job's target, it keeps
     going and retargets to the newest (more segments). If not, it calls
     `IndexWriter::rollback()` to discard every uncommitted operation and
     starts the right job for the newest snapshot. On completion: commit
     with the payload, build a reader, warm, publish (gate in 7).
   - *Unusable or none:* full rebuild into a new `g-<n+1>` from a
     streaming newest-wins merge of the target snapshot's segments
     (identifier-sorted; newest seq wins; tombstones omitted). One
     commit at the end. A rebuild is never retargeted. Whether a newer
     snapshot abandons it is decision 12; abandoning means drop the
     writer, delete the directory, start over for the newest snapshot. An
     unpublished build is discarded by deleting its directory directly;
     nothing else can hold it. On completion: reader, warm, publish.
   - *Generation ownership (R2-B):* each generation directory has exactly
     one `Arc<Generation>`, shared by its writer (and so its merge
     threads) and every `RankedReader` built from it, including
     successive readers of one in-place generation. `Generation` has a
     `retired` flag, set only inside the publish gate when a reader from
     a *different* generation is published. Its `Drop` deletes the
     directory only if `retired` is set, so the last request holding an
     old reader finishes first. The active generation is never retired,
     so graceful shutdown keeps it for reuse.
   - *Crash:* recovery is decision 3's validation; nothing else is read.
   - *Indexer error:* logged; the last published reader keeps serving;
     the job is retried at the next adoption.
   - *Search off* (`--search off`): the indexer is not started and the
     search directory is neither created nor read.
10. **Warm-up.** Before a reader is published it runs a fixed warm query
   set (common English words and each mediatype) so the first visitor
   does not pay the spike's 6.8 s cold first query.
11. **Writer settings.** `--search-writer-heap` (default 320 MB),
    `--search-index-threads` (default 4), Tantivy's default log merge
    policy on, so physical segment count stays bounded after many
    appends.
12. **Publishing cannot starve a rebuild (`indexer-7nd.5`).** A full
    rebuild takes 12 to 15 minutes at 129M; a new edition can be adopted
    every 60 s. While it adds documents, and once more before its commit,
    a rebuild compares its target with the newest adopted snapshot:
    - **append of the target** (decision 3's append-ancestor relation,
      with the target as the held state): keep building;
    - **anything else:** abandon and start over for the newest snapshot,
      **unless** an earlier rebuild was already abandoned this way and
      none has completed since; then keep building.
    A completed rebuild commits and publishes its own target, even though
    the served snapshot is newer (the publish gate of decision 7 allows
    it; stale-membership rules apply). The next job then runs for the
    newest snapshot: an append is caught up in place, anything else is a
    new rebuild, which may again be abandoned once.
    - The bound is one in-memory flag: set when a rebuild is abandoned for
      a newer snapshot, cleared when a rebuild is published (a completed
      rebuild is a published one). A failed job leaves it as it was. It is not persisted: a restart loses the
      unfinished build anyway. Shutdown abandons any rebuild.
    - The relation is evaluated at most once per newly seen manifest id,
      not at every check: it hashes every segment descriptor.
    - The pinned target keeps its packs mapped, and a published seq is
      never rewritten, so a rebuild can read its target to the end after
      later manifests have dropped those segments.
    - Why appends never abandon: the result is exactly one catch-up behind.
    - Why other manifests abandon at all: after a `full` crawl or a
      rollup of segments the target holds, the finished index could only
      be replaced by another full rebuild.
    - Why only once: `index-crawler refresh` rolls the delta segments up
      after every 8 (`--rollup-after`), which is not an append for any
      target that holds one of them. At a short refresh cadence those
      rollups alone would starve the build. With the bound, at most one
      build is thrown away between two completed ones, so a needed
      rebuild publishes within about two build times, whatever is
      published (failures and restarts aside).

## One order, every path

Adoption path (every reload and startup): **verify manifest → store
edition {new snapshot, current reader} → notify indexer**. Nothing else.

Indexer path (every job): **validate generation → apply (open / catch up /
rebuild) → commit with payload (skip for open) → build manual-reload
reader → warm → publish under the gate → retire superseded generation
directories when their readers drop**.

| Path | Chunks and lookups | `/v1/search` while it runs | After it |
|---|---|---|---|
| Startup, paired generation | served at once | scan until warm (seconds) | ranked, `search_sequence = sequence` |
| Startup, no or unusable generation | served at once | scan | ranked after rebuild |
| Append reload | new edition at once | ranked from the old reader, stale membership (decision 7) | ranked, equal sequences |
| Non-append reload | new edition at once | ranked from the old generation, stale membership | ranked from the new generation |
| Catch-up superseded (non-append) | unchanged | unchanged | uncommitted work discarded, next job for the newest snapshot |
| Rebuild, appends adopted | new edition at once | old reader (stale membership) or scan | publishes its target, then catches up in place |
| Rebuild, non-append adopted, none abandoned since the last completed one | new edition at once | old reader or scan | abandoned, rebuild for the newest snapshot |
| Rebuild, non-append adopted, one already abandoned | new edition at once | old reader or scan | publishes its target, then rebuilds for the newest snapshot |
| Indexer error | unchanged | last published reader, or scan | retried at next adoption |
| Crash or restart | — | scan until a reader is warm | newest update-eligible generation, else rebuild; others deleted |
| Search off | served | scan | scan |

What stays true on every path: chunk serving and lookups never wait on
search; a request sees one snapshot and at most one reader with
`search_sequence <= sequence`; the published reader never regresses;
no uncommitted index state is ever readable.

## Response additions

`/v1/search` gains two fields; nothing is removed or renamed:
- `ranked: bool`: true when the answer came from the title index.
- `search_sequence: u64 | null`: the manifest sequence the ranking
  reflects (null on exact lookups and the scan).
On the ranked path `total_is_lower_bound` is false and `truncated` is
null unless `busy`, `budget` or `depth`.

## Known costs and risks (from the spike)

- BM25 statistics include deleted documents until merges or a rebuild;
  ranking may drift slightly after many refreshes. Accepted.
- English stemming changes matching from today's exact tokens
  ("radios" now finds "radio"). Non-English titles get lowercasing only
  in effect. Accepted for this change.
- A very common word costs about 70 ms (four threads) at 129M; under
  concurrent load the existing admission limits bound it.
- A full rebuild at 129M needs about 15 minutes and about 12 GB extra
  disk on the measured hardware.
- A rebuild that finishes after appends is published up to a build time
  behind, until the catch-up commits. A rebuild that finishes after a
  non-append (decision 12) is published knowing another rebuild follows;
  if the server restarts in between, that index is not opened (decision
  3) and search scans.
- An in-place catch-up commits only once it has caught up with the newest
  append (decision 9). It assumes deltas are applied faster than they
  arrive; the spike applied 60k changes at 129M in under 10 s. This
  amendment does not change that.

## Unverified hypotheses

None. `indexer-7nd.1` go (high, empirically-tested,
`docs/spikes/title-index-at-scale/finding.md`). The full-rebuild
streaming merge and Tantivy's merge policy under repeated appends were
not measured; they are covered by tests here, not by a spike.
