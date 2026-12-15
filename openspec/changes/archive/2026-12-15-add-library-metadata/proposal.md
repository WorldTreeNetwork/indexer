# add-library-metadata

> **ACTIVE BUILD**

## Why
Downstream library search needs a replayable unsigned metadata corpus without coupling optional acquisition to signed publication.

## What
- Add isolated resumable full sweeps and a network-free versioned streaming reader.
- Preserve sparse values, identity binding and conservative normalization.

## Impact
- Capability: ADDED requirements in ingest-crawler
- ADRs: ADR-005 in ARCHITECTURE.md

## User journey & surfaces
No new UI because this supplies an offline source consumed by subsequent library indexing; existing catalogue publication remains independent.

## Preparation
Revised against 2e1c133 feed evidence, 26c2c30 inconclusive capacity evidence, ingest-crawler living spec and current scrape/main code. Decisions 3/4 in steer.md authorize separate library-format and full sweeps. Campaign grant authorizes scoped activation after preparation; no deployment, fold or push. Final author vendor: OpenAI/Codex, retaining Fable initial design attribution.

## Out of scope
- Delta sweeps, GC, production scheduling and placement.
- Real capacity and coverage approval: indexer-2h4.11.
