# Library search for Open Stacks

Architecture draft · indexer-2h4 · for discussion before OpenSpec

A reader types **Adams hitchhiker 1979**. The surname lives in a creator field,
the title in a signed catalogue record, and the year in Archive metadata. The
search engine needs to find the edition that satisfies all three clues, then
return the record the catalogue serves today.

**Build one combined Tantivy document per visible identifier for an opt-in
library search.** Keep a replayable, unsigned copy of normalized Archive fields
beside the catalogue. Start with creator, subject and year. Measure description
cost separately. Keep the current title index serving during the experiment.

The [HTTP contract](../openspec/specs/serve-http/spec.md) requires every analyzed
term in ranked search to match title or identifier. The [Torznab contract](../openspec/specs/serve-torznab/spec.md)
also has its own consumers. Both remain in force. This proposal changes no
running behavior.

## Where the data lives

```mermaid
flowchart LR
    IA[Archive scrape] --> V[Validated page]
    V --> C[Existing catalogue writer]
    C --> S[Signed snapshot]
    V --> N[Normalize optional fields]
    N --> E[Unsigned sorted metadata runs]
    S -->|Visible records| J[Merge by identifier]
    E --> J
    J --> L[Library Tantivy generation]
    S --> T[Existing title index]
    L -->|Ranked identifiers| H[Read page from pinned snapshot]
    S --> H
    H --> R[Catalogue records]
```

The signed snapshot alone determines membership, title, identifier, infohash,
size, mediatype and collections. A metadata row can help find an item. It cannot
create a result, replace a download target or resurrect a deletion. There is no
change to packs, signatures, peers, WASM or catalogue torrents. The item page
can continue fetching live details. Those details can differ from indexed text.

A title-only candidate list would lose both Adams editions before reranking.
Merging top results from separate title and metadata searches also loses mixed
queries when neither index matches all terms. One combined document lets a
single collector rank, count and paginate the full intersection. The cost is
duplicating title postings while both indexes run. If the experiment succeeds,
evaluate serving the old query plan from the combined schema under parity tests.

Use compressed, identifier-sorted files for the first build. The existing
[newest-wins walk](../crates/index-server/src/ranked/entries.rs) already supplies
the other side of a streaming left join. This avoids a database lookup per
record and keeps Postgres off the request path. Reconsider the Mjolnir Postgres
sidecar if incremental updates need random access or several writers. It could
replace the files without changing retrieval.

## Acquisition and refresh

1. **Probe the feed.** In an isolated crawl request creator, subject, date,
   language and description alongside the [current fields](../crates/index-crawler/src/scrape.rs).
   Preserve the query, page and attempt token and existing page validation.
   Compare response bytes, rejected pages, missing fields and truncation with
   the current projection across media types. Compare a small sample with item
   details. If larger pages impair crawling, keep a separate sweep and test a
   bulk source. Avoid a catalogue-wide series of per-item requests.
2. **Backfill existing records.** Run a resumable sweep. Ordinary incremental
   crawling alone would miss unchanged items. Write validated batches to
   temporary files, sync and rename before advancing a separate checkpoint.
   Key batches by sweep and page so replay is idempotent. Record gaps and retry
   them independently of signed publication. Never make the publisher wait on
   a failed metadata write.
3. **Normalize once.** Store identifier, source update time, observation batch,
   normalization version and bounded values. Accept scalars and arrays, trim
   and deduplicate, retain creator and subject boundaries. Extract a year only
   from an unambiguous year or calendar date. Keep language for coverage
   analysis. Decode HTML to plain text, discard scripts and styles, collapse
   whitespace and cap description bytes at a UTF-8 boundary. Count malformed
   and clipped values. Choose caps from observed distributions before backfill.
4. **Compact and join.** Sort runs externally. Prefer the newest source update,
   breaking ties by observation order. A complete replacement clears removed
   fields. A failed fetch supplies no replacement. Walk one verified snapshot,
   emitting a document even when metadata is missing. Ignore orphan rows.
   Bind reused metadata to the observed infohash where available and discard
   mismatches. Track unmatched and unbound rows separately.
5. **Refresh in batches.** For the pilot, freeze each completed sweep and build
   offline. For steady state, test collecting changes on accepted crawl pages
   plus a periodic reconciliation sweep for metadata-only edits. Union changed
   identifiers from both streams, resolve against the target snapshot, delete
   old documents and insert visible replacements in one commit. A deletion
   needs no metadata event. Rebuild if continuity cannot be proven. Set cadence
   from measured lag, update volume and build time.

## Query contract

Propose `GET /v1/search?mode=library&q=Adams%20hitchhiker%201979`. Leave the
default route, hall browsing, empty input, exact identifier and 40-hex infohash
precedence unchanged. Exact lookups bypass enrichment. A successful library
response adds `mode=library` and an opaque `generation` to the existing JSON
fields. Keep `search_sequence` for the indexed manifest sequence. Metadata may
advance without a new manifest. Require clients to check the echoed mode so
an older server ignoring the parameter cannot masquerade as library search.

```mermaid
sequenceDiagram
    participant U as Reader
    participant A as Search handler
    participant L as Library reader
    participant S as Served snapshot
    U->>A: Library query and optional type
    A->>A: Pin compatible snapshot and reader
    A->>S: Apply existing exact lookup rules
    alt Exact match or browse
        A-->>U: Existing response
    else No compatible library reader
        A-->>U: 503 library_unavailable
    else Ranked library query
        A->>A: Acquire shared search permit
        A->>L: Filter, count and collect ranked page
        L-->>A: Totals, counts and page identifiers
        A->>S: Resolve identifiers under chunk budget
        S-->>A: Visible records with served fields
        A-->>U: Records, sequence and generation
    end
```

Offer an explicit title-search retry on unavailability. Never present a
metadata outage as zero matches. On a generation change between pages, restart
pagination to avoid mixing orders. A client can detect this by comparing the
returned generation before appending records.

### Matching and ranking

Use the [ranked analyzer](../crates/index-server/src/ranked/schema.rs) consistently
at write and query time. Every analyzed term must match at least one indexed
field. A four-digit term can match the year or ordinary text, so a title like
*1984* stays searchable. Apply mediatype as a non-scoring filter. Keep language
out of free text. Never interpret user input as a query language.

Start with field-weighted BM25, scoring the best matching field per term to
limit credit for duplicated metadata. Give title and creator the strongest
weights, then subject and identifier components, then description. Test bounded
bonuses for a complete creator name in either order, a creator token plus a
distinct title token, and an exact year paired with another clue. Preserve
creator boundaries so names from two authors cannot form one complete name.
Break ties by ascending identifier. Weights and bonuses are hypotheses.

| Fixture | What the ranker must distinguish |
| --- | --- |
| Douglas Adams | Both editions by Adams above *Reading Douglas Adams* |
| beer mathematics | Gerald Beer's mathematics book above *Mathematics of Brewing Beer* |
| hitchhiker 1979 | The 1979 edition above the identically titled 1990 recording |
| motifs art deco | Subject terms identify the right *Pattern Book* |
| owls at dusk | Only description text supplies the remembered phrase |

The Beer judgment encodes one plausible intent. Add counterexamples where the
reader wants brewing, and where a surname is also a common title word. Compare
results with and without each bonus on held-out queries before tuning defaults.

Reuse the [ranked executor](../crates/index-server/src/ranked/exec.rs) boundaries.
Count all matches in the indexed edition, including per-type counts. Hydrate
only the page from the pinned served snapshot. Drop deleted or filter-mismatched
records without refill. Preserve depth limits, shared admission through the
end of work, empty busy or budget responses and hard errors for corrupt reads.
No Archive calls during search.

## Publication and recovery

Identify a generation by catalogue lineage and sequence, metadata checkpoint,
schema and analyzer versions, and ranking configuration. Build in a staging
directory. Commit, sync the directory, reopen and verify document counts,
sample lookups and fixture parity before atomically switching a durable pointer.
Sync its parent directory. Publish the reader with a compatible snapshot in
one in-memory edition. An older reader is usable only on the same history and
never ahead of the snapshot. Retain the previous compatible generation until
rollback checks pass and outstanding readers drain.

On restart validate the pointer and generation before advertising readiness.
A corrupt or incompatible generation falls back to the previous compatible
one or disables library mode. Title search remains independently available.
Test interrupted builds, a lost checkpoint, metadata-only updates, snapshot
rollback, deletions, duplicate page replay and a reader swap mid-request.

## Evidence required before rollout

The [offline suite](../crates/index-server/tests/fixtures/library-search/README.md)
at `8a03b67` satisfies **4 of 13** judgments. All nine misses lack a target in
the returned results. This is a synthetic regression set, not a production
success rate. Reproduce with

```sh
cargo test -p index-server --test ranked_search library_search -- --nocapture
```

| Stage | Decision evidence |
| --- | --- |
| Offline comparison | Run identical queries through both modes. Preserve all four required cases. Target 12/13 with creator, subject and year, then 13/13 with descriptions. Report each target rank and investigate misses individually. |
| Storage trial | Compare title alone, combined short fields, and combined with capped descriptions on the same stratified sample. Measure compressed source and index bytes per item, temporary merge space, peak memory, crawl throughput and rebuild time. |
| Capacity trial | Project disk by media type and include active, staging, rollback and merge space. Verify against free space on the target VM. Run with merges enabled alongside title and Torznab traffic. Compare cold and warm p50/p95/p99, queue waits, chunk reads and budget failures for 10- and 100-result pages. |
| Opt-in release | Agree on latency, capacity and freshness limits from the trial. Require a successful rollback drill, measured coverage by field and media type, and no regression against agreed title-service limits. Expose coverage, lag and failures without logging raw queries. |

The [production notes](LEARNINGS.md) record 83 minutes for 90.9 million title
records on four vCPUs and cold pages exhausting a 128-chunk budget. Bound
indexing and merge workers together. Stop the trial if it starves serving.
If descriptions exceed the budget, ship the short fields separately and keep
the description case visibly pending.

The next design decision is whether the scrape projection and combined index
fit the host. Capture that measurement before committing to a refresh interval
or changing the default UI. A future OpenSpec change should cover ingestion,
HTTP semantics and recovery. Prowlarr search and grab verification is a separate
integration test. This proposal adds no Torznab capabilities, external media
IDs, episode parsing or fuzzy matching.
