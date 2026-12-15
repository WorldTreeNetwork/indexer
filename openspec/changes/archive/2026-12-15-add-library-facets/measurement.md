# Bounded local mechanism measurement

One synthetic 1,000,000-visible-record fixture; debug test profile, one search thread. Build and fixture time: 261.23 seconds. Queries ran once each, in recorded order, on a development host also running compilation/tests; no controlled CPU, cache or memory isolation. The raw timings and exact tier counts are in measurement.json.

The planted common/decile/centile terms select 100%%/10%%/1%% of records. The sparse query has nine strict matches before filters and enables the disjoint weaker tier. All sixteen query/filter cases returned available facets at the exact 1,000,000 per-tier threshold. Facet time includes fast-field aggregation and base selection; ranking is timed separately. Slow broad/sparse filtered cases demonstrate real cost, not a latency promise.

Command: `LIBRARY_FACET_MEASUREMENT=<change>/measurement.json cargo test -p index-server --test library_facets broad_local_measurement -- --ignored --nocapture`. A prior run was stopped before completion to add the 10%%/1%% planted cohorts; it contributes no timing evidence.

The threshold remains exactly 1,000,000 per Decision 13. This is neither a production sizing result nor evidence about catalogue coverage, deployment fit, concurrent request load or rollup pressure. Those remain with .11. Multithread/segment boundary behavior is covered separately by deterministic tests.
