# add-serve-json-search

> **ACTIVE BUILD**

**Rigor:** change

Authority: the human asked to wire the website to the live catalog
(2026-12-06, "let's wire this thing up") and approved a JSON search
route. Bead `indexer-6fq`; it unblocks `indexer-n0k`.

## Why
The static website (SvelteKit, `src/`) searches the catalog from the
browser. The only search today is Torznab `/api`: RSS/XML, Newznab
categories instead of IA mediatypes, no per-mediatype counts, and no
direct infohash or identifier lookup in the same call. The site needs
all of that as JSON.

## What
- Capability `serve-http`: ADDED requirements "Title search as JSON" and
  "Catalog summary as JSON" (`GET /v1/catalog`, the manifest for browsers).
- `GET /v1/search?q=&type=&offset=&limit=` returns records in the same
  JSON shape as `/v1/items`, a total, per-mediatype counts of the scanned
  window, and whether the query resolved as an exact infohash or
  identifier.
- The title scan is Torznab's: every token must match the title,
  identifier order, the same `max_window`, chunk budget and admission
  (semaphore and queue). Both routes share one limiter.
- Same CORS layer and `x-manifest-sequence` header as the other `/v1`
  routes.

## Out of scope
- Browsing a mediatype with an empty `q` (`indexer-jqr`).
- Ranking. Results stay in identifier order.
