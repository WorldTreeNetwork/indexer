# Tasks

- [x] Fresh advise after preparation (accept, reviews/2026-12-13-round2-advise.md; contract design.md 9aa571f20666, spec 7662a980e3a3)
- [x] Implement network-free codec, streaming verified reader and normalization
- [x] Implement isolated resumable bounded full sweep and atomic head
- [x] Add ADR-005 and offline acceptance coverage
- [x] Verify focused library-format and index-crawler tests

## Owed from advise 2026-12-13 (send-back, reviews/2026-12-13-advise.md)

- [x] Stale-row retention: drop it (sweep row always wins) or define the clock, "incarnation" and a bound so no prior row is permanent
- [x] State the stored row schema: which fields are source, which are derived, where derivation runs, and the absent / unrequested / clipped states
- [x] Head records query and projection; a later sweep that differs is refused without a named override; define "lineage"
- [x] Oversize response: bound enforced while reading, immediate resumable stop naming a smaller page size, no eight-attempt retry; add the scenario
- [x] State membership of items without btih and the default query; scope living "Fresh scrape request", "Record normalization" and "Crawl command" against the library command
- [x] Delta spec: testable independence scenario, seal-boundary crash, corrupt head recovery, shrink guard, changed resume input and clipping scenarios; split the two requirements

## Verification record

- `cargo test -p library-format`: 3 passed.
- `cargo test -p index-crawler`: 13 unit, 21 canonical integration and 12 library integration tests passed.
- `cargo clippy -p library-format -p index-crawler --all-targets -- -D warnings`: passed.
- Scoped rustfmt and `git diff --check`: passed.
- Seal interruption uses explicit fault hooks at durable boundaries; tests do not simulate hardware power loss.
- No live Archive acquisition, production changes, population coverage or capacity approval. Remaining release evidence belongs to indexer-2h4.11.
