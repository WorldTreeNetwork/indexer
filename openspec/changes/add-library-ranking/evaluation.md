# Frozen library ranking evaluation

Policy `library-ranking/1` frozen in 5f930cd before holdout retrieval. Policy SHA-256 and every historical fixture/baseline verified unchanged after evaluation. No holdout tuning. Actual QueryReader over signed fixtures plus library-format snapshots; no HTTP behavior changed.

| Split | Fields | Policy | MRR@10 | nDCG@10 | Recall@10 | Empty | Grade-zero hits | Returned |
|---|---|---|---:|---:|---:|---:|---:|---:|
| development | short | Strict | 0.923077 | 0.923077 | 0.923077 | 0.076923 | 2 | 18 |
| development | short | Blended | 0.923077 | 0.923077 | 0.923077 | 0.076923 | 7 | 23 |
| development | prose | Strict | 1.000000 | 1.000000 | 1.000000 | 0.000000 | 2 | 19 |
| development | prose | Blended | 1.000000 | 1.000000 | 1.000000 | 0.000000 | 7 | 24 |
| holdout | short | Strict | 0.225806 | 0.197414 | 0.177419 | 0.781250 | 0 | 10 |
| holdout | short | Blended | 0.596774 | 0.577861 | 0.586022 | 0.343750 | 8 | 41 |
| holdout | prose | Strict | 0.838710 | 0.767363 | 0.725806 | 0.187500 | 0 | 30 |
| holdout | prose | Blended | 0.951613 | 0.937169 | 0.924731 | 0.031250 | 8 | 54 |

All four original baseline cases remain satisfied in strict/blended, short/prose. All 12 non-description cutoffs pass with short fields. The description case fails with short fields and passes with prose. `original-cutoffs.json` records every target rank.

Binary relevance is grade >=2; grade 1 is counted separately as weak, never a binary positive. MRR/recall average over queries with binary positives (13 development, 31 holdout). nDCG uses gain 2^grade-1 and averages over nonzero ideal gain (13/31). Empty rate includes all 13/32 requests. Grade-zero means unlisted in the grades; development lists positives only, so its false-positive count is a conservative unjudged-hit proxy. Holdout has an independently frozen rubric and omitted zero grades. The sole no-positive holdout query stays empty in all four runs.

Blending does not reduce any measured MRR/nDCG/recall intent-cohort mean versus strict mode in either split/tier. It raises grade-zero hit counts from 0 to 8 on holdout (8/41 short returned hits; 8/54 prose). Grade-1 hits rise from 0 to 4 short and 5 prose. Development gains no binary recall from blending and adds five grade-zero hits. Specificity therefore worsens despite improved holdout recall. Per-query/cohort metrics are in `evaluation.json`; these synthetic model judgments do not establish population relevance.

Historical title-only baseline remains untouched: development MRR/nDCG/recall 0.307692, empty 0.538462; holdout MRR 0.096774, nDCG 0.089908, recall 0.080645, empty 0.906250. Metadata plus prose and weaker matching explain this comparison; no causal production claim. Language free-text policy, alias expansion and UI/HTTP behavior are not implemented here.

Reproduce:

```sh
LIBRARY_RANKING_HOLDOUT=1 LIBRARY_RANKING_REPORT="$PWD/openspec/changes/add-library-ranking/evaluation.json" cargo test -p index-server --test library_ranking -- --nocapture
```

Holdout inputs, blind grades and historical baseline were not changed. Freeze manifests and evaluation evidence are committed separately from the policy freeze.
