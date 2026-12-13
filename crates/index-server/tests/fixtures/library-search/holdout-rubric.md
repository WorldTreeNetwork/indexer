# Blind relevance grading, version 1

Read only this rubric, `holdout-queries.json`, and `holdout-candidates.json`.
Judge each query against the entire shared candidate corpus. Candidate order
and identifiers carry no relevance information. Do not run search or inspect
retrieval output, development judgments, or implementation code.

Use the supplied metadata as the complete evidence. Interpret the text as a
library search request. Allow reasonable ambiguity; do not invent missing facts.
Missing creator, year, language or description means unknown, not evidence of
satisfying a requested constraint. A language or date in the query is a requested
constraint. Distinguish a work from commentary about it, and an edition or format
from another edition or format. For an identifier query, judge the identifier.

Grade each query/candidate pair:

- 0: irrelevant, or contradicts the central requested work or subject.
- 1: weak but plausible alternative; partial topical overlap or an adjacent work
  that could help, while failing a significant requested detail.
- 2: relevant; meets the central intent, but lacks confirmation of a requested
  detail or is a reasonable alternative to the most specific request.
- 3: ideal; directly satisfies the request and its explicit details according
  to the available metadata. Multiple candidates can be ideal.

Omit grade-zero pairs. Consider every candidate, including those with missing
metadata. Do not force a positive label when none is warranted. Supply a brief
metadata-based rationale for each positive grade. Record uncertain interpretations
in the per-query note. Do not infer any desired score distribution.

Return a JSON object with these fields (the shapes below are illustrative,
not actual judgments):

```json
{
  "schema_version": 1,
  "judge": "model identity and version",
  "provenance": "Blind model judgments over synthetic inputs; no retrieval inspected",
  "queries": [
    {
      "query_id": "query ID from the input",
      "intent": "one primary category from the list below",
      "note": "interpretation or uncertainty, or empty string",
      "grades": [
        {"candidate_id": "ID from the input", "grade": 2, "reason": "metadata evidence"}
      ]
    }
  ]
}
```

Include every query exactly once, even if its grades array is empty. Each
candidate may appear at most once per query. Grades must be integers 1–3.
Choose one primary intent: creator, title, edition, language, description,
subject, format, exact-id, typo, or no-match. Choose intent from the query's
request rather than retrieval behavior. Do not add queries or edit the inputs.
