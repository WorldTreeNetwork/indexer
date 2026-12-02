# Spike: ia-btih-scrape

Node: `indexer-7kz.1` (index-format). Run 2026-12-01, five requests to archive.org.

## Claim

The Internet Archive scrape API exposes the btih per item, so the index builds
without fetching per-item `.torrent` files; item count is tens of millions and
the index is low GB.

## Probes

1. `GET https://archive.org/services/search/v1/scrape?fields=identifier,btih,title,item_size,mediatype,collection&q=collection:prelinger&count=100`
   → `{items, count, cursor, total}`; total 10580; 100/100 items carry `btih`
   (40 hex chars), `title`, `item_size`, `mediatype`, `collection` (list).
2. `q=*:*`, `fields=identifier,btih`, `count=100` → `total` 129,357,278.
3. `q=btih:*` → same total (the `btih` field is not a usable filter).
4. `GET https://archive.org/download/0001_Beef_Rings_the_Bell_00_00_41_00/0001_Beef_Rings_the_Bell_00_00_41_00_archive.torrent`
   → SHA-1 of the bencoded `info` dict = `adfa0a4686d4254b5d22d9088f6b40a1188f790b`,
   equal to the scrape `btih`. Piece length 524288.
5. `q=*:*`, six fields, `count=1000` → 995/1000 items have `btih`; 0 missing
   `title` or `item_size`; mediatype mix image 32%, movies 31%, texts 23%,
   audio 10%, data 3%, software 1%. `collection` lists include user favourite
   lists (`fav-*`); after dropping them, 1.56 collections per item on average.

## Result

- **btih per item: go.** The scrape API returns the v1 infohash for 99.5% of
  sampled items, and it matches the real `_archive.torrent`. No per-item
  `.torrent` fetch is needed to build the index. Pagination is the `cursor`
  token; `count` up to 10000 per request.
- **Scale: corrected.** 129M items, not tens of millions. Measured record size
  (binary infohash, `fav-*` dropped) is ~121 B raw, ~61 B with zlib -9, so the
  record set is ~16 GB raw, ~8 GB compressed. Still single-digit-to-low-tens
  GB, not low GB. The format must not assume the record set fits in RAM, and
  ingest needs ~13k scrape requests (10k per page) per full pass.
- Items without `btih` (~0.5%) are skipped by ingest; the format requires an
  infohash on every record.
- `collection` must drop `fav-*` entries; otherwise records balloon.

confidence: high
verification: empirically-tested
spike-artifact: docs/spikes/ia-btih-scrape/finding.md
