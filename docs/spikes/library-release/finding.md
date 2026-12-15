# Library release verification

**Production NO-GO.** Local functional verification and bounded concurrent HTTP trials passed. Representative host capacity, recovery/gateway behavior and feed coverage remain release gates, tracked in **indexer-26s** and **indexer-mzg**. Completing indexer-2h4.11 records this decision; it does not authorize enablement or deployment.

Evidence reconciled 2026-12-15: regression evidence at 7f07959, real website journey at f7cbaf3, and closed load node .12 at 52d1655 (root FACT 21). No production access, live customer data, cache drops or product changes. Final reconciliation reads existing evidence only.

## Actual website and API

The ignored Rust integration test creates 40 signed records and matching SnapshotWriter metadata in four equal language/year quadrants, builds via library::tick, serves the real router on ephemeral localhost and starts the actual Vite website with CATALOG_UPSTREAM pointing to it. Playwright Chromium navigates the website through its dev proxy. Browser requests outside that exact local origin are aborted; no catalogue response is mocked.

The final journey passed in **11.03 seconds**. It checked unsigned Alice metadata and title-match explanation, signed edition links and an exact fixture-bound magnet hash, ten records per page, disjoint page 2 and nonempty paging identity. Language alone selected 20 records, year alone 20, conjunction 10; blank inputs restored 40 and omitted filters. Filter application from page 2 cleared page and identity; an explicitly stale identity restarted page 1 with the visible disclosure. Eight ready-library API responses succeeded. A second real router without configured enrichment returned an actual 503 through Vite; the visible title-retry link removed filters, selected title mode and rendered ten signed results.

Evidence: [ui-tests.log](ui-tests.log), [browser driver](ui-journey.mjs), [ready Vite log](vite-ready.log), [outage Vite log](vite-outage.log). Owned Vite processes were cleaned up. Initial link-selector, navigation timing and wrapper-process issues were corrected in the harness; no product defect was observed. This verifies the dev proxy, not the intended production gateway.

## Concurrent HTTP: overload versus paced service

Both .12 trials used 10,000 synthetic signed records, real separate title/library readers, actual HTTP clients and a metadata refresh under traffic. Full methods and limitations are in [the load finding](../library-http-load/finding.md).

The initial eight-client closed-loop overload trial configured two concurrent requests and **zero queued**. Over 60.763141958 seconds it returned 285,199 HTTP-200 responses: 182,623 title and 102,576 library. Of these, **282,537 were busy truncations** (180,994 title, 101,543 library). Only 1,629 title and 1,033 library responses were untruncated candidates. The old tuple format did not preserve body validity, so these candidates cannot be called verified useful successes. Its all-response low latency and nominal-60-second response rates primarily measure rejection, not successful service. Refresh took 4,427 ms; observed sampled process VmHWM reached 149,476 KiB. Disk peak was not measured in that run.

The paced follow-up retained default admission (**2 concurrent / 8 queued**) and four clients offering at most four requests/s each. On two allowed CPUs with an 8 GiB process RLIMIT_AS, it completed **1,044/1,044 valid useful HTTP-200 responses**, with no transport/body errors or truncations, in **65.110637598 seconds**: **16.034 requests/s** actual total. This is a different workload and admission configuration, not a controlled before/after product comparison.

| Paced path/query | Useful responses | Useful requests/s | p50 / p95 / p99 ms |
|---|---:|---:|---:|
| title / owl dusk | 262 | 4.024 | 22.009 / 106.220 / 157.836 |
| title / topic7 | 260 | 3.993 | 13.558 / 42.411 / 75.732 |
| library / owl dusk | 262 | 4.024 | 67.668 / 131.307 / 187.975 |
| library / topic7 | 260 | 3.993 | 26.487 / 57.716 / 80.702 |

Paced refresh took **4,388 ms**; retained-head rollback **482 ms**. Sampled peak owned logical disk was **17,331,407 bytes**, process VmHWM **70,384 KiB**, and sample-window process CPU consumption **53.16 seconds**, including build, server and clients. Sampling every 200 ms can miss short peaks; logical file bytes exclude allocation overhead. RLIMIT_AS limits virtual address space, not RSS; there was no enforced disk cap. Resource figures include clients and server, exclude compiler and other host processes, and do not establish host fit. CPU affinity 0,1 was confirmed. Other host activity was not isolated.

The paced trial also passed filtered offset-page disjointness, old-identity generation truncation after refresh, original identity restoration after retained-head rollback, and an empty budget-truncated response from a fresh AppState with a one-chunk hydration budget. These are measured local mechanisms. Budget exhaustion is not physical signed-pack I/O failure; retained-head rollback is not historical-binary compatibility or crash recovery. First responses followed build and warm-up probes; neither trial measured true OS-cold tails.

Evidence: [paced summary](../library-http-load/paced-summary.json), [paced raw outcomes](../library-http-load/paced-v1.json), [overload summary](../library-http-load/summary.json), and [overload tuples](../library-http-load/requests.json). The earlier repeated-400-row [capacity microbenchmark](../library-capacity/finding.md) remains historical mechanism evidence, superseded for local HTTP coverage by .12; it never established representative capacity.

## Regression and frozen quality evidence

[Server regression log](server-tests.log): **66 passed, zero failed, one intentionally ignored broad measurement** across library HTTP/facets/index/ranking/search, hall browse and Torznab suites. Coverage includes default title/API behavior, exact bypass, signed hydration binding, filter/count oracle matrices, opt-in bounded facets, normalization rebuild, missing counts, paging identity, outage/title availability, admission/disconnect handling, pinned editions, dropped stale hits, chunk-budget exhaustion, index recovery/publication, and Torznab category, pagination and magnet/grab behavior. These deterministic fixture checks do not prove physical failure recovery or representative-host behavior.

[Frontend regression log](frontend-tests.log): **38 passed across four files**. These component/client tests supplement the real integrated journey above.

[Frozen ranking evaluation](../../../openspec/changes/archive/2026-12-15-add-library-ranking/evaluation.md): independently graded synthetic prose holdout recall@10 was **0.924731 blended versus 0.725806 strict**; blending added **eight grade-zero hits among 54 returned hits**, while the no-positive query stayed empty. Original four baseline cases and twelve non-description cutoffs passed. The ranking suite passed again without tuning policy or changing frozen inputs. Improved synthetic recall comes with weaker specificity; these model judgments are not patron or population relevance evidence.

## Remaining release gates

- **indexer-26s — representative host, recovery and gateway:** catalogue-scale diversity and enforced resource budgets; peak allocated refresh/rollback disk; true OS-cold tails; concurrent title service, repeated rollup starvation/lag; crash recovery, historical-binary normalization rollback, signed-pack I/O faults; intended gateway 503 passthrough and title retry. Small local trials and Vite passthrough do not discharge these gates.
- **indexer-mzg — feed coverage and identity:** representative paginated short/prose sweeps across media strata, clipping and metadata-only fidelity, unbound btih/orphan rates, language/year coverage and acquisition costs. The prior [400-row prefix sample](../library-feed/finding.md) is insufficient for population inference.

No product defect was observed in retained local checks. The implemented UI/API behavior has direct end-to-end evidence and bounded paced service has useful-response evidence. **Production remains NO-GO** until those follow-ups supply sufficient proof and separate rollout authority is granted.

## Reproduction

Run from repository root with the pinned Rust toolchain, Bun/Node and installed Playwright Chromium. These are the recorded commands; final reconciliation did not rerun live tests.

```sh
cargo test -p index-server --test library_http --test library_facets --test library_index --test library_ranking --test library_search --test hall_browse --test torznab
bun run test:unit -- --run src/lib/indexer/catalog.spec.ts src/lib/indexer/search-url.spec.ts src/lib/components/LibraryFilters.svelte.spec.ts src/routes/search/page.svelte.spec.ts
cargo test -p index-server --test library_release_ui -- --ignored --nocapture
cargo test -p index-server --test library_release_load -- --ignored --nocapture
python3 docs/spikes/library-http-load/summarize.py
cargo test -p index-server --test library_release_load --no-run
python3 docs/spikes/library-http-load/run-paced.py
python3 docs/spikes/library-release/verify-evidence.py
```

For isolated overload reproduction and exact paced wrapper behavior, follow the .12 finding and harness: the unfiltered ignored-test command can now select both ignored load tests. Preserve retained evidence before rerunning either trial.
