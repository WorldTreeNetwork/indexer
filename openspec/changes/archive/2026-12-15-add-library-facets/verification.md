# Verification and limits

Fresh independent protocol advise accepted round 1 at reviews/2026-12-14-advise.md.
All immutable reviewed contract/evidence SHA-256 values still match that review.
Frozen library/ranking.rs remains SHA-256 74c02c25921ff09cb1e85ee76c1ea0522806cde9b50833703865d998ecc53c3d.
No signed-format, canonical-crawl, query-alias, frontend or deployment changes.

Checks completed:

- cargo test -p library-format: 6 passed, including pinned source digest, 601 aliases / 183 codes, feed classification and conservative negatives.
- cargo test -p index-server: 259 passed, no failures; the opt-in broad measurement test was ignored in this suite and then run explicitly. This gate preceded the final test-only click-through/rollback/depth/budget additions.
- Final cargo test -p index-server --test library_facets: 6 passed, one separately exercised ignored measurement. Independent oracle, planted exact 0/9/10 membership, typed four-digit year, missing/mismatched/unknown/multi-code values, both filters/media, filtered-base rank parity, analyzed-empty regression, N boundaries, click-through properties and v1/v3 incompatible normalization rebuilds.
- Final cargo test -p index-server --test library_http: 12 passed, including unchanged default responses, exact/hall bypass, validation, paging, generation mismatch, runtime limit changes without rebuilding, depth facets and budget discard.
- cargo test -p index-crawler: 46 passed, preserving canonical and source normalization regressions.
- cargo clippy -p library-format -p index-server --all-targets -- -D warnings: passed after final test changes.
- Scoped rustfmt check, git diff --check and conductor packet lint: passed. Workspace cargo fmt --all --check reports existing formatting differences outside this scope (including crates/index-crawler/src/clock.rs); these were left untouched.
- cargo package -p library-format --allow-dirty --offline: built and verified the packaged crate. Archive inspection confirmed exact source bytes, provenance, notices, data license, package license-file and self-contained tests. Nothing published. Workspace MIT license unchanged.
- Explicit one-million-document local measurement passed; measurement.md and measurement.json record method, raw results and limits. Exact provisional default remains 1,000,000.

The openspec executable is absent on this host, so openspec validate could not run. Contract hashes, required delta/scenario structure and the independent accepted review were checked locally instead. No new acceptance decision is claimed by the builder.

Normalization rollback test simulates an incompatible future payload (v3) under the current binary and confirms withdrawal/rebuild from the same source. It does not execute a historical binary or measure deployed outage. No production access, representative host-fit/cold-cache/concurrent-load/rollup measurement, full-corpus language census, UI by-eye review, fold or push. These remain with successors, especially .10/.11. No by-eye boxes are owed by this backend node.
