---
spike_id: library-scale
bead: indexer-26s
run_at: 2026-12-15
verdict: no-go on the current production host (disk); two defects fixed
---

# Library search host capacity

**The complete data set does not fit on the production host.** The catalogue
VM's drives have 18 GB and 23 GB free. One short-projection source snapshot
is about 75 GB and one library index generation about 19 GB.

The planned catalogue-size library build on the workstation was stopped at the
owner's request because it made the machine unusable. Figures marked
*measured* come from runs that completed. Figures marked *scaled* multiply a
per-record measurement on 2.02M real records by the catalogue size.

## Measured

- **Production replica.** All 60,683 chunks of the signed catalogue were
  mirrored and imported (90,884,774 records). Under 4 CPUs of quota on four
  physical cores, 8 GiB and no swap, the server chose the production thread
  plan (2 indexing, 2 merge) and built the title index in 17.6 min
  (15.1 indexing, 2.5 merging): 6.94 GB final, 9.23 GB peak on disk, 1.37 GiB
  peak anonymous memory, no OOM event. The same build took 83 min on the
  production VM, so this host is about 4.7 times faster for this work.
- **Real corpus.** The 2,023,846 catalogue records covered by the Archive
  sample, signed locally, with their real metadata rows. On two CPUs at low
  priority, 90 s of paced load at 20 requests/s: 1,080/1,080 library and
  717/720 title responses useful (three valid empty title pages), none
  truncated. Library p50/p95/p99 14/57/255 ms; title 5/16/93 ms
  ([summary](real-corpus-load-summary.json)).
- **Gateway.** Through `mjolnir-gateway` at production commit 7748f64d with
  TLS and the deployed route file, a library 503 arrives with byte-identical
  body and headers, CORS included. The production site build, cross-origin,
  shows the title retry and gets ten signed records
  ([check](gateway/check.log), [journey](gateway/journey.log)). With the
  backend down the gateway answers 502 without CORS headers; the site shows
  "Search unavailable" and a title retry that cannot succeed.
- **Production VM, read-only.** 4 vCPU, 7.9 GiB, data drive 18 GB free of
  224 GB (93% used), state drive 23 GB free of 210 GB. Catalogue packs 15 GB,
  title index 6.7 GB.

## Defects found and fixed

1. **The refresh worker verified the whole source every tick.** An idle
   server spent 25.9 s of CPU per 30 s re-reading a 2.15 GB snapshot. Scaled
   to production that is one core and 75–97 GB of page-cache churn without
   end. The worker now re-verifies only when the head or the snapshot file's
   identity changes, or when a build needs the rows. Idle CPU after the fix:
   9 ms per 30 s.
2. **A build could fail on "No such file or directory".** The byte-threshold
   check stats every index file every 256 documents and raced with merges
   deleting segment files. The first build on the real corpus failed this way
   after 104 s. A vanished file now counts as zero; the next build completed
   first time.

## Scaled to the catalogue

| Item | Per record | At 90.9M records |
|---|---:|---:|
| Source snapshot, short | 819 B | 74.8 GB |
| Source snapshot, prose | 1,064 B | 97.1 GB |
| Same, zstd level 3 | 77 B / 143 B | 7.0 GB / 13.0 GB |
| Library index, short | 211 B | 19.2 GB |
| Library index with descriptions | 284 B | 25.8 GB |
| Library build, one thread | 30–37 µs here | about 0.8–0.9 h here, 3.5–4.4 h on the VM |

A sweep also keeps its page spool until the snapshot is written, so
acquisition peaks near twice the snapshot size. A refresh holds the active and
the staging index generation together. Every catalogue refresh makes the
library generation non-current and starts a full rebuild, so `max-lag` must
exceed the refresh interval plus the build time or library mode answers 503
between builds.

## After update-library-snapshot-compression

The crawler now writes snapshots and its page spool zstd-compressed. Sealed
with the production writer from the same 2,023,904 real rows: 77.2 bytes a
row for short fields and 143.3 with descriptions, digests equal to the
uncompressed form. At 91.3M rows that is 7.0 GB and 13.1 GB, with a spool of
similar size during a sweep. The server built from the compressed source in
97 s and answered 360/360 library and 240/240 title queries. The source now
fits the state drive. One 19 GB index generation still does not fit the data
drive's 18 GB, and a refresh needs two.

## Not measured

Catalogue-size library build and serving, OS-cold tails, peak disk during
refresh and rollback, rollup starvation, crash recovery, the older binary
(normalization 1, `3c2526c`, built) against a new index, and pack I/O faults.
Packs are memory-mapped, so a truncated pack would fault the process rather
than return an error. `serve.sh`, `sample.py`, `load.py`, `queries.py` and the
`tools` crate (`synth`, `localcat`, `merge`) are ready for a host that can
carry the run.
