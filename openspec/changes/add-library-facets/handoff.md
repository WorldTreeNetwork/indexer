# .10 handoff

Request `facets=language,year` explicitly with `mode=library`. Unrequested facets
are absent; requested over-limit dimensions are null. A zero count is exact,
not unavailable. Keep manual filtering and clearing possible when counts are
null. Each dimension echoes its own scope (only itself cleared) and tier totals;
counts describe that scope, not guaranteed post-click totals. Adding a filter
can enable weaker matches. Language values overlap for multilingual documents.
`library.filters` and mediatype counts retain the .7 filtered-answer contract.
Generation/policy identity, hydration, no snippets and title retry from offset0
are unchanged. Exact/hall bypass still has `library: null`.

Only exact canonical two-letter codes are accepted as query identities; no query
alias expansion was added. Source normalization covers the 183 two-letter codes
with 601 aliases. Unknown includes missing, malformed and unrecognized values,
including plain `Greek` (the source names `Greek, Modern (1453-)`) and decorated
labels. Do not reinterpret unknown as a specific language. Internal diagnostics
are bounded and contain source labels; never expose them via HTTP or UI.

Normalization v2 invalidates v1 generations and rebuilds from the unchanged
verified library source. During rebuilding the .7 library-unavailable/title-retry
path remains necessary. Rolling back to an older normalization also rebuilds;
keeping a source snapshot does not make the newer index readable to that binary.
No deployed migration was tested. Release/rollup load, population coverage and
host fit remain .11 questions. The local million-document debug trial supports
only the tested mechanism; the 1M per-tier limit remains provisional.

Implementation: `library/facets.rs`, `library/http.rs`, `library/store.rs`;
wire tests: `tests/library_http.rs` and `tests/library_facets.rs`;
source mapping and licenses: `crates/library-format/src/language.rs` and `data/`.
