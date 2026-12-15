# add-library-search

> **ACTIVE BUILD**

## Why
Clients need explicit mixed-clue library retrieval and unsigned edition context without changing title/Torznab defaults or mistaking outages for empty results.

## What
- Add explicit library HTTP mode, blended ranking, paging identity and bounded separate context.
- Preserve exact/hall behavior; share admission/depth/chunk limits and hydrate from one verified Edition.

## Impact
- serve-http: ADDED library protocol requirements; existing title contract unchanged.
- ADR-007 in ARCHITECTURE.md.

## User journey & surfaces
No new UI because this supplies HTTP for .8; website explicitly requests mode=library later. API examples and .8/.9 handoff are in design.md.

## Preparation
Read campaign FACTs 1–13 and .7, ADR-006, in-flight .5/.6 deltas and current reader/ranking implementation. Decisions 7–10 settle protocol forks. H1 local source evidence at Mjolnir 2b6aca3d checked against deploy/catalog/gateway-catalog.toml; deployed behavior deferred to .11. Dependency .6 through 9172e13 usable. Recorded campaign grant authorizes prepared .7 activation; independent protocol advise required before act. Preserve ranking.rs frozen bytes.

## Out of scope
- Frontend .8, alias/facet expansion .9, production/deployed gateway/load evidence .11.
- Ranking policy changes, signed changes, fold or push.
