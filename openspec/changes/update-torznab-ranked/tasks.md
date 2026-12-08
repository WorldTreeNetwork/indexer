# Tasks

- [x] Orchestrator settled `cat` on the ranked path (steer.md, DECISION 2)
- [x] Fresh advise after preparation (grok-arch-review, reviews/2026-12-08-advise.md, decisions 1–5)
- [ ] Share the ranked query, hydration and admission path between `search.rs` and `torznab.rs`
- [ ] Category filter in the ranked query, matching `torznab::categories` for every family
- [ ] Torznab ranked path: edition loaded once, stale hits dropped, `depth` header, exact total
- [ ] Tests for both paths: existing scan scenarios with indexing off; ranked order, totals past the window, `cat` families, depth, stale hits, busy and budget
