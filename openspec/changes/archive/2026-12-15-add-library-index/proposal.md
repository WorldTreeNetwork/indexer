# add-library-index

> **ACTIVE BUILD**

## Why
Library search needs a recoverable combined reader over signed visible records and optional unsigned metadata, while existing title service stays available.

## What
- Add bounded configurable library generations, reader, evidence and typed filter mechanisms.
- Coalesce full replacements with proven history and finite lag safety.

## Impact
- Capability: serve-http, ADDED library index requirements.
- ADR-006 in ARCHITECTURE.md.

## User journey & surfaces
No new UI because this supplies the reader/configuration consumed by subsequent ranking and HTTP nodes; current unconfigured server behavior stays unchanged.

## Preparation
Revised against .3 26c2c30 (host fit inconclusive), .4 e00d778/6e64ba3 and ADR-005, current ranked/store history proof and configuration. Decisions 5/6 settle draft forks. Recorded campaign grant and explicit resume authorize prepared .5 activation. Independent schema advise required before act. Final author Codex, preserving Fable draft attribution.

## Out of scope
- Ranking/query policy, HTTP responses and UI: .6 onward.
- Alias expansion: .9; production capacity, rollup-load and lag sustainability: .11.
- Signed format changes, fold, push and deployment.
