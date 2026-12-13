---
spike_id: library-capacity
hypothesis_id: library-capacity
source_synthesis: null
verdict: inconclusive
version-pinned: tantivy@0.27.0
run_at: 2026-12-13T06:09:54.992516+00:00
---

# Combined library retrieval capacity

## Claim Tested
Combined retrieval fits a representative host alongside title traffic.

## Minimal Test
An isolated Rust workspace uses actual Tantivy 0.27.0 with title-only, short metadata, and short-plus-capped-prose projections on the identical frozen corpus from indexer-2h4.1 (2e1c133). Forty thousand documents repeat 400 rows 100 times, with unique synthetic identifiers. Each variant has one writer thread, a 50,000,000-byte writer budget, four commits and an explicit final segment merge. Query trials run one library thread with a concurrent title-query thread, 300 searches each. The library loop alternates unfiltered retrieval and conjunction of language plus year; it collects exact counts and top 50 and checks repeat stability and offset-page equality. The query adds an ASCII title token from a row with both filter fields, ensuring a nonempty combined-filter result.

## Evidence
`bench/src/main.rs` defines the complete benchmark and assertions. `bench/Cargo.lock` pins resolved dependencies. `repro-command.sh` builds with at most two compilation jobs and writes indexes to a fresh owned work directory. `results.jsonl` records per-variant results; `evidence.log` captures compiler output and Python child-process resource accounting. `environment.json` identifies the local host, resource visibility, toolchain and SHA-256 of the frozen input.

## Verdict: inconclusive
This experiment can compare isolated local index projections, but cannot establish the stated representative-host claim. The machine is a development host with 12 visible CPUs and about 15 GiB memory, rather than the prior four-vCPU production host. No production access is authorized or used. Returning go would substitute a cache-friendly repeated-row benchmark for production evidence.

## Interpretation and limitations
- Repeated rows preserve sample field lengths but compress vocabulary, term distributions, languages and dates; unique synthetic identifiers do not restore diversity. Forty thousand documents are far below roughly 91 million catalogue entries. No linear extrapolation is justified.
- Every projection indexes language and year identically so dual filtering is comparable; title-only here means searchable text is title-only, not an exact production title schema. Metadata text combines creator and subject; prose uses the upstream locally capped description as-is, without production HTML cleaning.
- The candidate blend uses one cross-field BM25 query with title boost 4. It is a mechanism probe, not the accepted production fallback/blending policy or an evaluation of relevance. No exact-lookup precedence or match explanation is implemented.
- Filters compare raw source language strings and a four-digit date prefix, not a settled normalization contract. Unknown dates are explicit. Counts apply to this repeated corpus. Sparse metadata from the feed remains sparse.
- First-search latency follows index construction and explicit merge; page cache is hot and never dropped. Warm tails combine filtered and unfiltered searches. These are in-process closed-loop timings, not network response times or true cold-cache tails. Fixed-snapshot repeated top-50 and offset-page equality does not establish page stability across refreshes or deletes.
- Two generations of final disk bytes is an arithmetic rollback estimate, not measured peak disk during atomic publish. Before-merge disk may include obsolete files. Explicit merge time excludes any background merges already performed during indexing. No directory-fsync crash recovery or power-loss test is performed.
- Python `resource.getrusage(RUSAGE_CHILDREN)` peak RSS covers all three variants in one process and does not provide per-variant attribution. The writer budget is a Tantivy setting, not an OS memory cap. No cgroup resource isolation is imposed; background host work can affect results.
- Concurrent title traffic searches the same variant's index, not the production title index alongside a separate library corpus. No signed catalogue pack hydration, chunk cache or request admission is present. Admission failures and chunk-budget failures are **unmeasured**, not zero. Update/refresh overlap, generation swap, rollback, storage sidecar cost, query cancellation and production queueing remain unmeasured.

## Recommended Follow-Up
Orchestrator should keep the capacity decision open. Commission a separately authorized representative-host trial with a substantially more diverse corpus, explicit CPU/memory/disk limits, the intended production blend and normalization, separate title traffic, real catalogue hydration and admission accounting. Include OS-cold runs, concurrent refresh/merge, peak two-generation disk, filtered pagination under refresh, and recovery. Use this scaffold only as an API/mechanism probe; do not choose production field set, refresh cadence, or host budget from it.

## Observed local results

| Projection | Build seconds | Explicit merge seconds | Final bytes | Two-generation estimate bytes | Warm mixed p95 ms | Filtered / unfiltered count |
|---|---:|---:|---:|---:|---:|---:|
| title | 0.239 | 0.083 | 1456299 | 2912598 | 0.0198 | 100 / 300 |
| short | 0.306 | 0.086 | 2172154 | 4344308 | 0.0347 | 100 / 1700 |
| prose | 0.692 | 0.164 | 6563110 | 13126220 | 0.0578 | 100 / 4000 |

All three variants passed fixed-snapshot repeat and offset-page checks. Filters were raw `eng` and year-prefix `2019`; query was `music OR software OR book OR william`. Counts are documents including repeated rows, not distinct Archive editions. The timed benchmark process completed in 1.719 seconds with peak RSS 59,216 KiB, zero major page faults, and exit code 0. Such a short run is a mechanism microbenchmark, not a sustained-load capacity trial.

The first build used an outdated TopDocs collector call; `build-attempt-1.log` preserves the compile error. The first runtime assertion exposed a partial ASCII token extracted from a non-ASCII title; `runtime-attempt-1.log` preserves that failure. The probe now selects an ASCII title before deriving the token. GNU time was unavailable, so the final wrapper uses Python child resource accounting and a 300-second timeout. Final build and runtime succeeded. The compilation job cap and runtime timeout bound work; neither provides CPU quota or hard memory isolation.
