---
spike_id: library-feed
hypothesis_id: library-feed
source_synthesis: null
run_at: 2026-12-13T06:03:17.972138+00:00
time_spent_min: 8
verdict: go
version-pinned: null
---

# Archive scrape projection acquisition

## Claim Tested
Archive scrape supplies useful short fields and bounded description samples at tolerable cost.

## Minimal Test
Eight sequential public GET requests, 100 rows each, across texts, audio, movies and software with btih present. Paired short and prose projections use distinct query-derived field tokens, following crates/index-crawler/src/scrape.rs. Each response has a 16 MiB limit and 30 second timeout; no retry. This is an identifier-prefix stratified convenience sample, not a random or population-representative estimate. The endpoint has no version pin.

## Evidence
Raw *.json responses and *.request.json request URLs, timestamps, status and latency accompany summary.json. Run `sh docs/spikes/library-feed/repro-command.sh` for deterministic offline analysis; sample.py without --offline reacquires live mutable results. evidence.log records the offline checks. capacity-corpus.jsonl supplies 400 rows with UTF-8 descriptions capped at 4096 bytes; raw responses preserve unclipped source data.

Present per 100 rows (date means source date, not validated publication year):

| Medium | Creator | Subject | Date | Language | Description | Prose bytes |
|---|---|---|---|---|---|---|
| texts | 23 | 96 | 36 | 57 | 98 | 62231 |
| audio | 38 | 100 | 20 | 20 | 98 | 67106 |
| movies | 24 | 99 | 20 | 23 | 98 | 60346 |
| software | 57 | 96 | 49 | 51 | 100 | 112953 |

## Verdict: go
Go for a bounded downstream capacity experiment, with sparse filter coverage preserved explicitly. All eight responses returned HTTP 200; paired identifiers match and all media memberships pass. Short projections total 97,630 bytes; prose totals 302,636 bytes (3.10 times short). These are uncompressed response-body bytes, not wire or durable index size. Observed timings are in request artifacts; this tiny sequential trial cannot establish sustainable crawl throughput or production cost.

Seven descriptions exceed 4096 UTF-8 bytes (maximum 22,042); clipping is local, after acquisition, and therefore saves no acquisition bandwidth. Server-side clipping or fidelity against per-item metadata was not established. No transport or detected cross-query replay failures occurred; cursor pagination and retry replay were not exercised. Short-projection descriptions were not requested, so their absent values are not coverage failures.

Language is absent in 43/80/77/49 rows respectively. No source language arrays with multiple values occurred; raw values remain unnormalized, so alias and delimiter ambiguity is unresolved. Date is absent in 64/80/80/51 rows; each present date contains exactly one four-digit candidate year by the documented regex, with zero ambiguous/unparsed cases and zero multivalued date arrays. A regex candidate is not proof of publication year. Subjects have 33/29/21/49 multivalued rows. Preserve unknown and multivalued values rather than inventing filter values.

## Alternative sources and downstream limits
Prefer scrape projections for the next isolated trial because this sample acquires all requested fields in one request per page. Per-item /metadata may provide fidelity checks or exceptional refreshes but introduces one request per item; not measured here. Bulk dumps might improve acquisition cost but availability, freshness and schema were not measured. Do not select a production refresh policy from this trial. The 400-row corpus overrepresents identifier prefixes; capacity work must replicate or enlarge with explicit bias and cannot extrapolate host load from these timings. Signed catalogue, crawler and production configuration are unchanged.
