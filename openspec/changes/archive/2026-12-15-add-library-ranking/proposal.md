# add-library-ranking

> **ACTIVE BUILD**

## Why
Mixed library clues need reproducible retrieval while strong known-title matches retain priority and sparse queries automatically gain weaker results.

## What
- Add a bounded policy over the actual QueryReader, with strict and blended comparison modes, typed filtering, exact counts and deterministic paging.
- Freeze development-selected policy before evaluating the untouched holdout; report relevance and false positives by split/cohort and short/prose tier.

## Impact
- serve-http: ADDED library ranking mechanism, no HTTP behavior.
- ADRs: none; index schema/history/lag remain ADR-006.

## User journey & surfaces
No new UI because this supplies the ranking mechanism for later HTTP/UI nodes.

## Preparation
Read .2 b6850d1 frozen evaluation contract and development fixtures, .5 a842efa/5528173 QueryReader/schema, root FACTs1–10 and node acceptance. Inputs usable; contract prepared under campaign grant. Tune development only. Holdout documents/queries/grades remain unread until policy freeze; original fixtures and historical baseline remain unchanged. Change rigor, no architecture/schema changes requiring advise.

## Out of scope
- HTTP integration .7, aliases/facets .9, production/load .11; no signed changes, fold or push.
