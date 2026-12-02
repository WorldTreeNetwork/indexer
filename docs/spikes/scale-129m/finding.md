# Measurement: scale-129m

Change: `add-index-format` (node `indexer-7kz.1`). Run 2026-12-01.

## Claim

At 129M records the index is ~19 GB, and the segment builder peaks at
≤ 512 MiB with the default `max_entries` = 4,194,304.

## Method

`cargo run --release -p index-format --example scale` builds **one full
configured segment** (4,194,304 entries, 256 KiB chunks) through the streaming
`SegmentBuilder` into a sink that counts chunks and keeps nothing. A counting
global allocator records peak heap from just before the builder starts,
including the term map, strings and allocator-visible overhead.

Synthetic records: identifier ~25 B, random 20 B infohash, 4–7 title words
drawn skewed from a 200k-word vocabulary plus a year, one or two collections,
mediatype. Raw field payload is 109 B per record (spike measured ~121 B for
real IA records).

## Result

| Measure | Value |
|---|---|
| Build peak heap (full segment) | **220.7 MiB** |
| Build time (release, one core) | 24.8 s |
| Chunks | 2224 × 256 KiB |
| Stored bytes per record (all sections, padding included) | 139.0 B |
| Directory | 71 KB |
| Extrapolated to 129,357,278 records | 18.0 GB stored, 31 base segments |

Scaled to the spike's real 121 B payload (+12 B/record), the estimate is
~151 B/record, **~19.5 GB** in total. Padding is under 0.1%.

- Builder memory: **go**, with about 2.3× headroom under the 512 MiB target.
  Real titles carry more distinct tokens than this vocabulary, so the term map
  may grow. The cap is a config value if it needs to drop.
- Size: **go**. ~19 GB holds; it is not "low GB".
- Not measured: query-side peak memory (design bound: one chunk per query term
  per segment being merged, plus `limit` records), and real IA title-token
  distribution. ingest-crawler can rerun this example on real records.

confidence: medium (synthetic titles)
verification: empirically-tested
spike-artifact: docs/spikes/scale-129m/finding.md
