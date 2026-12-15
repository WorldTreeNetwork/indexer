# Library release verification

Decision: **NO-GO for release**. Local regression evidence passes, but representative nonproduction capacity and integrated website-to-real-API evidence remain insufficient. This is a verification outcome, not deployment authority.

## Reproduction and measured results

Run from repository root, 2026-12-15, main after ef35189. No production access, live customer data, cache drops or product edits.

```sh
cargo test -p index-server --test library_http --test library_facets --test library_index --test library_ranking --test library_search --test hall_browse --test torznab
bun run test:unit -- --run src/lib/indexer/catalog.spec.ts src/lib/indexer/search-url.spec.ts src/lib/components/LibraryFilters.svelte.spec.ts src/routes/search/page.svelte.spec.ts
```

Raw evidence: server-tests.log (66 passed, one intentionally ignored local broad measurement), frontend-tests.log (38 passed across four files). The server tests start real local HTTP listeners with bounded synthetic signed catalogues and matching metadata; frontend browser/component tests use their existing fixtures. These are separate layers, not a demonstrated integrated website and real backend session.

HTTP coverage includes opt-in/default mode, library outage and title availability, exact bypass, normalized filters, individual and combined filter oracle matrix, counts, paging identity, signed record binding, unsigned explanation/context, shared admission, disconnect handling, pinned generation during swap, deleted/retyped/rehashed hit removal, chunk budget exhaustion, hall and Torznab parity. Facet tests cover normalization rebuild, opt-in bounded distributions and missing counts. Index tests exercise recovery and publication mechanisms. Torznab tests cover category, pagination, magnet/grab behavior and cancellation. Passing fixture assertions do not prove representative gateway behavior or actual physical disk failure recovery.

## Reused evidence

Frozen ranking: openspec/changes/add-library-ranking/evaluation.md reports prose blended synthetic holdout recall@10 0.924731 versus strict 0.725806, eight grade-zero hits among 54 returned hits; no-positive query stays empty. This is independently graded synthetic quality, not patron relevance. Ranking suite passed again without changing frozen inputs or report files.

Capacity: docs/spikes/library-capacity/finding.md is explicitly inconclusive. Its 40,000 documents repeat 400 rows; concurrent traffic used the same index and warm cache. The 1.719-second run and 59,216 KiB child peak RSS do not establish sustained HTTP capacity. Its two-generation disk figure is arithmetic, not measured refresh/rollback peak. These historical measurements were not repeated or relabeled representative.

Metadata: docs/spikes/library-feed/finding.md is a bounded prefix sample, not population coverage or production acquisition cost.

## Unverified release blockers and follow-up

An integrated website using the real API with matching signed fixture and metadata, filter interactions, explanations, paging, outage and explicit title retry still needs a single reproducible journey. Component tests and real HTTP tests separately cannot substitute for it.

Sustained simultaneous separate title/library HTTP traffic, diverse representative corpus, explicit CPU/memory/disk limits, per-endpoint latency tails and admission outcomes remain unmeasured here. No new resource measurements were taken. True cold-cache tails were not tested. No host-fit extrapolation is justified.

Representative local gateway 503 passthrough and title retry, concurrent refresh/rollup starvation and finite lag, normalization rollback outage, filtered paging across refresh, actual signed chunk I/O failures, peak refresh/rollback disk and crash recovery need dedicated representative trials. Existing deterministic outage/budget/swap tests simulate mechanisms only. Projection pagination, population metadata coverage and unbound btih rates also remain insufficient for release.

No product defect was observed in these checks. No positive launch recommendation is supported. The orchestrator should retain release gates and commission the missing trials before enabling library search in production.

## Decision 14: integrated real website and API journey

The previously missing integrated journey now **passes**. Reproduce from repository root:

```sh
cargo test -p index-server --test library_release_ui -- --ignored --nocapture
```

Requires installed Node, Bun, Playwright Chromium and timeout. The ignored Rust test creates 40 bounded signed records and matching SnapshotWriter metadata, four equal language/year quadrants. It builds the library via library::tick, serves the actual router on ephemeral localhost, and starts the actual Vite website with CATALOG_UPSTREAM pointing to that listener. ui-journey.mjs drives Chromium through the website and dev proxy. Browser routing aborts every request outside the exact local website origin; it never fulfills or mocks catalogue responses. Vite process cleanup kills and waits for its direct Node child. Readiness is bounded at 60 seconds and each browser process at 120 seconds.

Measured checks: rendered unsigned Alice metadata and title-match explanation; edition links and magnet bound to the synthetic signed hash; ten records per page, disjoint second page and nonempty paging identity; language alone gives 20, year alone gives 20, conjunction gives 10, blank inputs restore 40 and omit filters. Applying filters from page 2 clears page and identity. An explicitly stale identity restarts page 1 with the visible disclosure. Eight real catalogue responses succeed in the ready journey. A second real router without a configured library produces a real HTTP 503 through Vite; the displayed title-retry link removes filters, chooses title mode, and renders ten signed results.

Evidence: ui-tests.log and vite-ready.log / vite-outage.log. Early harness attempts exposed collection-link selection, asynchronous navigation assertions, and Vite wrapper process ownership; these were harness issues resolved within this lane. No product defect observed. The dev proxy is exercised; this is not proof of deployed gateway behavior.

This section supersedes the earlier statement that integrated UI/API is unverified. **Release remains NO-GO** until the orchestrator reconciles .12 concurrent-load evidence and other outstanding representative-host gates. No production calls, product changes, deployment or push. The fixture is synthetic and small; this journey measures behavior, not resource capacity or population quality.

Final tightened hash-binding journey passed; see ui-tests.log for measured elapsed time. No owned Vite process remained after completion. Rust formatting and git diff whitespace checks passed.
