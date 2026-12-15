# Tasks

- [x] Implement bounded strict/blended ranking and deterministic typed-filter paging tests
- [x] Select and freeze policy using development only
- [x] Evaluate frozen policy on development and holdout short/prose using actual QueryReader
- [x] Report original cutoffs, MRR/nDCG/recall/empty/false positives and cohort regressions
- [x] Verify and persist exact paths

## Verification and handoff

- Policy frozen in 5f930cd before holdout retrieval; SHA-256 still matches policy-freeze.json. Every historical fixture/grade/baseline byte matches b6850d1.
- Frozen strict/blended short/prose evaluation: 4 ranking tests passed. Original four retained; 12 short cutoffs pass; description needs prose.
- Relevant regressions: library_index 15, library_search 2, ranked_search 16 passed.
- Clippy with warnings denied, scoped rustfmt and git diff checks passed.
- No architecture/schema change or independent advise gate for this change-rigor node; no self-accept review written.
- Evaluation report and per-query/cohort data are evaluation.md/evaluation.json; original-cutoffs.json records original ranks.
- .7 acquires QueryReader per query, calls rank, binds/hydrates results against the same Edition; exact lookups and HTTP behavior remain .7. Paging identity includes both returned policy and generation. Counts here obey all supplied filters; facet policy remains .9.
- Synthetic relevance gains are accompanied by extra grade-zero hits; no production relevance/capacity approval, fold or push.
