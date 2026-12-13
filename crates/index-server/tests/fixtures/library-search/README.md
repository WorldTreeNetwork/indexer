# Library search relevance fixtures

Run `cargo test -p index-server --test ranked_search library_search -- --nocapture`.
The test starts a local server with these synthetic records and sends each query to
the ranked JSON endpoint. Only signed fields enter the current index. Creator, year,
subject and description are inputs for evaluating the future enrichment in indexer-2h4.
Identifiers are deliberately opaque to avoid leaking those fields into title search.

Seven inputs reproduce published patron queries. Source keys beginning with
`fig2.1:` give the row of the Syracuse public-terminal log, and `section2.1`
identifies the authors’ discussion of a surname plus topic. The source inferred a
mathematics work by Gerald Alan Beer as a plausible intent. The brewing title in
this fixture tests that interpretation against a literal title match.
[Drabenstott, chapter 2](https://deepblue.lib.umich.edu/handle/2027.42/57991)

The `constructed` cases model partial titles, surname plus title, year and a
remembered description. `project` is the Douglas Adams example from the project
discussion. `exact-id` protects catalogue lookup. Log studies found frequent
partial-title and author/title queries and a strong preference for first-page
results. The mix here exercises different failures and does not estimate their
frequency among Archive users.
[Known-item searches and search tactics, four log studies](https://searchstudies.org/wp-content/uploads/2021/07/Transaction_logs_preprint.pdf)

All records (including edition details) and relevance judgments are test data.
For each query every listed relevant identifier should appear within its rank cutoff,
in any order. The two same-title editions test author recall and year disambiguation.
The score counts fully satisfied queries. Baseline cases must pass in CI. Other
cases print their observed ranks so improvements can land without freezing current
misses. Promote a case to required when its retrieval behavior ships.

## Expanded graded evaluation (indexer-2h4.2)

Run `cargo test -p index-server --test library_search -- --nocapture`.
Run `cargo test -p index-server --test ranked_search -- --nocapture` to verify
all original regression tests, including the unchanged 13-case evaluation.

`development-grades.json` is a separate development projection of those original
13 cases: original relevant judgments map to grade 2, without inventing ideal or
weak grades. It records its own provenance and primary intent classifications.
It is regression/development data, not independent evidence. No query permutations
or query/candidate pairs are counted as additional cases.

The holdout is 32 requests against 40 fictional records. Judge inputs, rubric,
freeze manifest and provenance are in the `holdout-*` files. `holdout-grades.json`
is imported byte-for-byte from the independent blind judge, OpenAI
gpt-6.3-astra (Codex), supplied by the orchestrator. Its SHA-256 is
`0667a1c7de697cf6bb1c22a195f78d5fef6ca4fe1487d1208063301c5401e49f`.
It contains 54 positive pairs; one request has no positives. Grades were frozen
before the first baseline retrieval. No tuning was performed. Both original
query and record files are unchanged. Holdout data does not enter development.

The evaluator starts a local real HTTP server and indexes title, identifier and
other signed fields only. Creator, year, language and prose are judgment evidence,
not silently indexed enrichment. It requests ten results, rejecting truncated
responses and duplicate hits. Output includes ranks (1-based; None means absent
from the retrieved top ten), per-query metrics, per-intent means and overall means.

Metric definitions and denominators:

- Binary relevance is grade >= 2; grade 1 is a plausible weak match only.
- MRR@10 is reciprocal rank of the first binary-relevant hit within ten, or zero.
  It and recall@10 average over `binary_n`, queries with any grade >= 2.
- Recall@10 divides retrieved binary-relevant records by all binary-relevant
  records in the judged corpus, including those beyond rank ten.
- nDCG@10 uses gain `2^grade - 1` and discount `log2(rank + 1)`, divided by the
  ideal descending-grade ordering. Its mean uses `graded_n`, queries with any
  positive grade. Weak-only cases can contribute here but not to binary means.
- Zero-result rate divides empty responses by all `n` queries, including no-match
  cases. It is an observation, not necessarily a failure.
- Queries with no positives are excluded from relevance means (undefined ideal
  gain/recall). `no_match_abstain=empty/no-positive` explicitly measures correct
  abstention; any nonempty response on these queries is a false positive response.
  Undefined group means print NA, not zero.

The saved `baseline.txt` contains deterministic metric/rank output from the first
run, without build timings. Re-run the command to reproduce it. These are synthetic
model judgments, not human judgments, production traffic, or population estimates.
Related intents share works, so requests are not statistically independent.
Sparse language/date fields and missing values test uncertainty, not Archive-wide
coverage. This small set is a starting point toward 200–500 independently judged
requests; it does not claim to reach that target. Future ranking work should
report changes on the frozen set without treating its labels as training data.
