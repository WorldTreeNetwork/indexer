# Tasks

- [x] Fresh advise after preparation (accept, reviews/2026-12-15-round3-advise.md, READER fable-arch-review; contract hashes recorded there)
- [x] Owed (advise 2026-12-15 F1): pin `type` over 128 bytes in library ranking as 400, never 500, in Decision 5, the delta and verification
- [x] Owed (advise 2026-12-15 F2): carry the design-only wire facts into the delta (answer field values, mismatch `total` 0, `depth`, numeric bounds, tier rule, context bounds and `matched` set, `source_generation`, `filters` echo, 503 header, Torznab untouched)
- [x] Owed (advise 2026-12-15 F3): repair lost spacing in the delta and add scenarios for invalid mode, unchanged defaults, no-token filter 400, depth, budget, equal-identity paging and bad filter values
- [x] Owed (advise 2026-12-15 F4): pin Cache-Control for library 200 and 400 answers
- [x] Owed (advise 2026-12-15 F5): pin upper-case, empty and empty-item `year`/`language` values
- [x] Owed (advise 2026-12-15 F6): title retry restarts at offset 0, in Decision 3, the `.8` handoff and the delta
- [x] Owed (advise 2026-12-15 round 2, R2-1): pin where the `type` 128-byte check runs (every `mode=library` request including exact and hall, or the ranking path only), on raw or trimmed value, and reconcile delta "Library validation" with "inherit all existing behavior"; add the case to the scenario
- [x] Owed (advise 2026-12-15 round 2, R2-2): pin the `library.filters` echo shape in the delta (keys `type`, `year`, `languages`; `year` when set including open ranges; `type` for unclassified and all; `languages` when absent)
- [x] Implement explicit library HTTP mode and strict parameter validation with exact/hall bypass
- [x] Implement shared-limit execution, paging identity and same-edition binding/context
- [x] Add ADR-007, example JSON and .8/.9 handoff
- [x] Verify protocol integration and unchanged defaults; persist exact paths

## Verification and handoff

- Full `cargo test -p index-server`: 251 passed across 19 groups, including 11 HTTP protocol tests.
- `cargo clippy -p index-server --all-targets -- -D warnings`, scoped rustfmt and diff checks passed.
- Frozen library/ranking.rs SHA-256 unchanged. No frontend, fold, push or production calls.
- HTTP coverage: decoded raw type boundary/padded aliases/multibyte exact and hall validation; filter echoes/empty inputs/count-before-dedup; exact/hall/default/Torznab preservation; no-store JSON503; generation identity and in-flight swaps; lag/source conflict/rollup outage; stale binding drops; description/year term context; shared permit after disconnect and cold hydration budget.
- Fixed the existing matched_fields forward-only postings seek assertion exposed by HTTP explanation of nonmatching fields; new integration coverage exercises it.
- Actual wire example: example-response.json. .8/.9/.10 client contract and paths: handoff.md. .8 must render creators/terms as text, preserve all navigation without invented counts, and disclose exact filter bypass/title retry loss. .9 owns facet/alias expansion.
- Local Mjolnir source proof only; deployed gateway behavior, generation churn, lag availability and capacity remain .11 release checks.
