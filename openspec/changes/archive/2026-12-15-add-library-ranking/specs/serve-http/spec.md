## ADDED Requirements

### Requirement: Mixed library clue ranking
Library ranking SHALL operate on an acquired QueryReader without HTTP or Archive calls. Each strict term SHALL match at least one indexed title/identifier/creator/subject/description or typed year field. Field-specific analysis and bounded development-selected bonuses SHALL preserve creator boundaries and title signals. When strict matches number fewer than ten, blended mode SHALL append weaker matches satisfying at least half of analyzed terms (rounded up), excluding strict matches. Every strong result SHALL precede every weak result. All candidates SHALL obey every typed filter.

#### Scenario: sparse automatic blend
- GIVEN a query with fewer than ten strict matches and additional partial matches
- WHEN blended retrieval runs
- THEN strict hits precede distinct weak hits and all hits satisfy filters

### Requirement: Bounded deterministic library pages
The policy SHALL reject more than 16 analyzed terms and cap requested depth at 10000, with overflow-safe offset/limit handling. Empty analysis SHALL return no results. Counts SHALL reflect complete selected match sets; pagination SHALL slice one deterministic ordering by tier, descending score and ascending identifier. Sparse selection SHALL depend on global filtered strict count rather than page size/offset.

#### Scenario: page consistency
- GIVEN a pinned QueryReader and fixed query/filter
- WHEN full and offset pages are requested repeatedly
- THEN counts agree and concatenated pages match the full order without duplicate identifiers

### Requirement: Frozen ranking evaluation
Policy tuning SHALL use development only and freeze before inspecting holdout. Actual QueryReader strict/blended retrieval SHALL be compared on unchanged development and independently graded holdout, with short/prose tiers, original four preserved, original twelve short cases and description case reported separately. Report MRR/nDCG/recall at ten, empty rate, false positives and intent-cohort changes without claiming population relevance.

#### Scenario: independent comparison
- GIVEN a frozen policy and unchanged input/grade/baseline files
- WHEN evaluation runs
- THEN split/tier/policy metrics and original cutoffs are reproducible and failures/regressions remain visible
