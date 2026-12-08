# add-ranked-title-search

> **ACTIVE BUILD**

Authority: the human said "activate" for intention `indexer-7nd`
(ranked-catalogue-search) on 2026-12-06, after the spike
`indexer-7nd.1` came back **go**. Bead: `indexer-7nd.2`. Bounds: the
engine stays in `index-server`; no signed-format change; no enrichment,
Postgres or Bun backend; no deploy; no commit without the human. Advise
is owed before act (architecture rigor).

## Amendment: rebuild starvation (`indexer-7nd.5`)
Added 2026-12-08, after the first build landed (2a210c3). Under the
accepted design any newer adoption abandoned a running full rebuild. A
build at 129M takes 12 to 15 minutes and the production server re-reads
the manifest every 60 s, so a catalogue that keeps publishing could keep
search on the scan for ever. The amendment (design decision 12) lets a
rebuild finish through appends and bounds how often other manifests may
abandon it. Authority: the human invoked `orchestrate` on `indexer-7nd`
on 2026-12-08 (run the whole intention); bounds as above, commits by the
conductor.

## Why
`/v1/search` today is the Torznab title scan: every query token must
appear in the title, results come in identifier order, the scan stops
after `max_window` (1,000) matches, and totals past that are lower
bounds. Over a catalogue of about 91M entries (129M planned) this makes
search on the website nearly useless for common words: no relevance and
no real totals. The spike `docs/spikes/title-index-at-scale/finding.md`
measured an embedded Tantivy title index on an 11.47M-record sample of
real production records, and on a 129M calibration built from perturbed
copies of that sample: 11.6 GB and 12 minutes to build at 129M, p99 10 ms
for a typical query mix and 70 ms for a word matching 16M titles (four
search threads, search only, excluding HTTP and record reads), and
an append-only refresh of 50k upserts plus 10k tombstones adopted in
under 10 seconds with newest-wins visibility verified.

## What
- `index-server` keeps a derived, rebuildable Tantivy title index under
  the data directory, paired with a catalogue edition by manifest id.
- It builds or catches the index up in the background after each
  manifest adoption. Chunk serving and lookups never wait for it.
- `/v1/search` title queries are answered from the newest ready index:
  BM25 relevance order, exact `total`, exact per-mediatype `counts` over
  every match, no window. Records are hydrated from the served edition.
- Until any index is ready (first start, or search disabled) the
  existing title scan answers, as today.
- Exact infohash and identifier lookups and Torznab are unchanged.
- Capability touched: `serve-http` (MODIFIED "Title search as JSON",
  ADDED "Ranked title index").

## Impact
- Capabilities: serve-http MODIFIED 1, ADDED 1.
- ADRs: will amend ARCHITECTURE.md (decision: embedded Tantivy, derived
  per-edition index, append catch-up, rebuild otherwise).
- New dependency: `tantivy` 0.27 in `index-server` only (never in
  `index-format`, `mesh-*` or any wasm build).
- Disk: about 12 GB per index generation at 129M; two generations exist
  only during a full rebuild. Operators can turn search indexing off.

## User journey & surfaces
- A visitor on the website's search page (`/search?q=popeye`) gets the
  most relevant titles first and a true result count in the heading and
  the type rail, instead of identifier order and "1,000+".
- Working: ranked results, exact totals and counts.
- Empty: a query with no match shows the existing "No results" state.
- Catching up after a new edition: results still come back, from the
  previous index generation, hydrated from the current edition; the
  response says which edition the ranking came from.
- Failed or not built yet: the response is the title scan as today
  (`ranked: false`), so the site's existing "partial results" notice
  appears. The site work that consumes the new fields is
  `update-site-search-ranking` (`indexer-7nd.4`).
- Off: with search indexing disabled, behaviour equals today's.

## Out of scope
- Torznab ranking: `update-torznab-ranked` (`indexer-7nd.3`).
- Site changes: `update-site-search-ranking` (`indexer-7nd.4`).
- A `sort` parameter (identifier order on the ranked path): follow-up,
  noted on `indexer-7nd.4`.
- Searching creator, subject or description: `indexer-2h4`.
- Non-English analysis, fuzzy or substring matching.
- Deploying to mjolnir and sizing its VM (separate thread).
