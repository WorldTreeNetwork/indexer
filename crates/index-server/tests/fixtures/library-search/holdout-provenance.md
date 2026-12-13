# Frozen holdout provenance

Prepared for indexer-2h4.2 under orchestrator DECISION 1, 2026-12-13.
The builder authored 32 distinct query requests and 40 synthetic candidate
records before running any retrieval against them. These are fictional records,
not sampled Archive items or patron logs. They are separate from the original
13 regression judgments and their published-query provenance. No held-out
relevance labels have been authored by the builder.

Candidate identifiers were assigned from a seeded random sample, and the shared
candidate list was shuffled with Python Random seed 2042. No answer lists or
per-query candidate subsets are provided. Related requests are deliberate
coverage, not independent user samples; the count is 32 requests, not the 1,280
query/candidate pairs. Do not claim population quality estimates or multiply
counts by permutations. Language and date coverage is deliberately sparse;
null fields represent unknown metadata rather than negative facts.

The immutable judge inputs are `holdout-queries.json` and
`holdout-candidates.json`. Their byte hashes and counts are recorded in
`holdout-freeze.json`. The grading contract is `holdout-rubric.md`.
Only these two JSON inputs and that rubric should be sent to the blind judge.

Independent model grades were supplied by the orchestrator from OpenAI
gpt-6.3-astra (Codex), which read only the two inputs and rubric, without
retrieval. The unchanged bytes are in holdout-grades.json; its checksum and
metric definitions are recorded in README.md. Grades were frozen before the
first evaluation. These are model judgments over synthetic records,
replaceable by human judgments later. No tuning was performed.
The current title-only index will receive only signed record fields; enriched
metadata here is evidence for judgments, not a change to the signed format.
