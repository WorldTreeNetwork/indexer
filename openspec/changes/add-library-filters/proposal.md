# add-library-filters

> **ACTIVE BUILD**

## Why
Readers need language and inclusive year constraints to find an edition from broad clues.

## What
- Add shareable language and year/range controls to library discovery.
- Request optional distributions, preserving manual controls when unavailable.
- Preserve constraints across search, halls, sorting and pagination; clear identity and offset when constraints change.

## Impact
- Capabilities: ADDED library-discovery filter requirements alongside in-flight add-library-results.
- ADRs: none.

## User journey & surfaces
Search astronomy, apply a language, an inclusive year/range, then both. Open the shared URL or use browser back to restore applied values. Clear constraints to recover from zero results. Blank browse cannot apply metadata filters; exact lookup and title retry disclose bypass/lost filters. Labeled responsive controls remain usable when distribution counts are missing, zero, unknown or unavailable.

## Preparation
Reconciled root FACTs 1–17, Decisions 7–13, .8 at 3c2526c, .9 at cf4e989, both HTTP/facet handoffs and current search URL, client, search bar and pagination. Outcome: still valid; ADDED filter requirement complements .8 without rewriting it. Root campaign grant and explicit builder instruction authorize dependency-ready change rigor. No external design/review required. No backend changes, deploy, fold or push.

## Out of scope
- Production capacity, normalization migration and gateway verification: .11.
- Ranking changes, metadata acquisition and query alias expansion.
