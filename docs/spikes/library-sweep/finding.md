---
spike_id: library-sweep
bead: indexer-mzg
run_at: 2026-12-15
verdict: go for acquisition, with two source defects to carry
---

# Archive library sweep: coverage, binding and cost at scale

The real `index-crawler library` acquired 2,023,904 items in both projections
through a recording proxy, with no rejected page and no failed run. Coverage
is uneven by medium and binding is sound. The sweep format is too large for
the production host; that is recorded in
[the scale finding](../library-scale/finding.md).

## Method

Frame: Archive items with a torrent (`btih:*`, 91,272,895 on 2026-12-15).
200 calendar days of `addeddate` were drawn with equal probability from
2001-01-01..2026-11-30 (seed 20261215) and every item added on those days was
swept, short then prose, with production page size 10,000. Each item has the
same inclusion probability, so pooled rates are population estimates; days
are clusters, so no confidence interval is claimed. The whole `etree` stratum
(289,446 rows) was also swept to exercise 29-page cursors. The `software`
stratum stopped at page 94 of about 149 when the workstation run was halted;
its catalogue-side figures are not used.

`record-proxy.py` forwards each crawler request once and keeps the raw body.
`tools/analyze` re-applies the production normalization (`library-format`) to
the raw pages. `tools/join` walks the verified production catalogue (manifest
`f0405767…`, sequence 2, created 2026-12-06, 90,884,774 records) once.

## Pagination and replay

768 accepted requests, 2.97 GB. One transport failure, when the driver was
killed mid-request. No HTTP status other than 200, no page rejected by
`check_page` or `check_order`. Short and prose sweeps of the same day returned
identical identifier sets: 2,313,348 of 2,313,350 paired rows matched; one
infohash and one short field changed between the two passes. A kill at page 24
of the software sweep resumed from its checkpoint and refetched exactly the
one uncommitted page (10,000 duplicates dropped offline).

## Coverage (day sample, share of rows)

| Medium | Rows | Creator | Subject | Year known | Language known | Description |
|---|---:|---:|---:|---:|---:|---:|
| texts | 1,081,514 | 58% | 66% | 67% | 86% | 69% |
| movies | 283,966 | 75% | 95% | 71% | 47% | 85% |
| audio | 224,875 | 63% | 89% | 49% | 24% | 89% |
| data | 190,025 | 80% | 84% | 79% | 5% | 91% |
| collection | 91,747 | 0% | 99% | 1% | 2% | 100% |
| image | 71,498 | 50% | 88% | 53% | 37% | 85% |
| web | 46,750 | 18% | 32% | 87% | 14% | 68% |
| software | 27,632 | 50% | 83% | 42% | 37% | 90% |
| etree | 5,897 | 100% | 79% | 100% | 5% | 98% |
| all | 2,023,904 | 59% | 77% | 64% | 58% | 78% |

A year filter excludes 36% of items and a language filter 42%; outside texts
a language filter excludes most items. 0.85% of rows carry a language value
that does not map to a code (909 distinct values; `Dari`, `en_US`,
`english-handwritten`, `pol;rus` lead). 1,336 present dates yield no year,
almost all in the form `YYYY-MM-DD HH:MM:SS+HH:MM`.

## Clipping and fidelity

- 6,676 descriptions (0.33%) exceed 4,096 bytes after cleaning and are clipped;
  the raw p99 is 2,278 bytes for texts and 10,493 for software, maximum 204,452.
  No short field was clipped. Largest prose page 13.5 MB against the 64 MiB limit.
- **46,242 descriptions (2.3%) arrive as arrays and are discarded as malformed.**
  `Field::description` accepts only a string. Those items lose their description.
- Against `/metadata/{id}` for 300 random sampled items: infohash equal 300/300;
  creator differs in 2, language in 0. The feed itself strips HTML from
  descriptions and returns dates as full timestamps, so a metadata value of
  `1979` reaches the crawler as `1979-01-01T00:00:00Z`. Three items have a
  date in metadata that the feed omits.

## Binding against the nine-day-old catalogue

| Class (day sample) | Rows | Share |
|---|---:|---:|
| Bound: same identifier and infohash | 2,006,868 | 99.16% |
| Infohash differs, item updated after the catalogue crawl | 16,891 | 0.83% |
| Infohash differs, no later update recorded | 87 | 0.004% |
| Orphan: not in the catalogue | 58 | 0.003% |

Mismatches are items whose torrent was regenerated after the catalogue was
crawled: about 0.09% of items a day, 1.3% of texts in nine days. Unbound rows
are hidden context, so the unbound share grows with the gap between the
catalogue crawl and the metadata sweep. In the complete etree stratum, 34 of
289,070 catalogue records were absent from the sweep and 351 of 371 orphans
were added after the catalogue crawl.

## Acquisition cost

| Projection | Seconds per full page | MB per full page | Full sweep of 9,128 pages |
|---|---:|---:|---|
| short | 9.4 | 4.0 | about 24 h, 37 GB transferred |
| prose | 9.3 | 6.4 | about 24 h, 58 GB transferred |

Latency is the Archive's time to first byte, so descriptions cost bandwidth
and disk, not time. The default query `*:*` would fetch 130.0M items and skip
the 38.7M without a torrent; `btih:*` avoids that.

The raw pages are kept outside git under `work/raw` on the workstation; the
per-day crawler directories and metadata responses were deleted after analysis.
Reproduce offline from the raw pages with `plan.py`, `tools/analyze`
and `tools/join`. `sweep.py` reacquires live, mutable data.
