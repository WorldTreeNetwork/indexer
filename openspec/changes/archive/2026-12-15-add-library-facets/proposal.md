# add-library-facets

> **ACTIVE BUILD**

## Why
Readers need usable language/year filters with exact bounded distributions and visible unknown coverage, while sparse blending and limited counts must not promise misleading destination totals.

## What
- Add opt-in self-excluding language/year distributions with independent tier totals and runtime per-tier refusal limits.
- Expand build-time canonical language normalization from a pinned licensed source, preserve unknowns and rebuild incompatible generations.
- Compare filtered totals and facets against an independent offline oracle and measure broad-query mechanisms locally.

## Impact
- serve-http: ADDED facet protocol and bounds.
- ingest-crawler: ADDED normalization-v2 evidence and migration requirements.
- ADR-008 during act. No signed format, schema or ranking-policy change.

## User journey & surfaces
No new UI because this supplies the API for .10. Controls must remain usable when counts are missing or null; existing .8 navigation and title retry remain in force.

## Preparation
Reconciled Fable draft under Decisions 11/12 and campaign FACTs 1–16; .7 187c94d/0d9cc6e handoff and .8 3c2526c are usable. Verified pinned language JSON, data license/provenance and Tantivy collector/fast-column source APIs; see preparation-evidence.md. Local runtime/oracle/broad-query checks remain act obligations, host measurement remains .11. Scoped campaign grant authorizes prepared .9 activation only; fresh protocol advise is dispatched by orchestrator. No take/implementation before accept.

## Out of scope
- Frontend .10, non-language/year facets, query-time aliases, filtered queryless browse.
- Production/load guarantees, deployed upgrade/rollback and host fit .11; no live migration, fold or push.
