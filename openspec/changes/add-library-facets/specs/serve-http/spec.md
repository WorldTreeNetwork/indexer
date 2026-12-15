## ADDED Requirements

### Requirement: Opt-in library facet protocol
GET /v1/search in library mode SHALL accept facets as one to eight comma-separated input items counted before deduplication, trimmed and ASCII-lowercased, each language or year. Invalid, empty, empty-item or unknown values SHALL return JSON 400 with no-store before exact/hall/ranking precedence. Facets SHALL NOT count as a metadata filter for queryless rejection. Title/default mode and Torznab SHALL ignore facets and preserve existing behavior. Without facets the response SHALL omit library.facets and preserve the .7 shape. Exact/hall/empty/busy/budget responses SHALL retain library:null. A requested ranked generation-mismatch response SHALL carry library.facets:null without admission. Ranked success and depth SHALL carry a facet object with limit and requested dimension keys only; unrequested dimensions SHALL be omitted.

#### Scenario: opt-in and validation precedence
- GIVEN no facet request, a valid mixed-case duplicate list, or an invalid list
- WHEN library exact, hall and ranked paths validate
- THEN absence preserves the existing response, valid items normalize, and invalid lists receive no-store 400 before bypasses
- AND the same facets parameter does not change title/default or Torznab behavior

### Requirement: Self-excluding blended distributions
Each requested dimension D SHALL describe the frozen blended answer under the supplied filters with D alone cleared. The base SHALL include strict matches and, only when its filtered strict count is below SPARSE_BELOW and analyzed terms exceed one, the weak matches selected by the frozen policy. Every dimension SHALL expose its base scope as the existing normalized filter echo, with its own filter cleared, and exact strong_total and weak_total. Existing fully filtered response total, tier totals and mediatype counts SHALL remain unchanged. Facet values SHALL NOT promise post-click totals or unions under multi-selection. Missing/null counts SHALL NOT disable manual filtering, clearing or hall/All navigation and SHALL NOT imply zero.

#### Scenario: sparse answer with broad base
- GIVEN a language-filtered answer with three strict hits and additional weaker hits, but its language-cleared base has at least ten strict hits
- WHEN language facets are requested
- THEN the base has weak_total zero and its value count describes strict matches, even though selecting that value can activate a weaker destination tier

### Requirement: Exact language distribution
A language facet SHALL contain scope, strong_total, weak_total, unknown and values. Unknown SHALL count base documents with no normalized code. Values SHALL list every code with positive document count, as {code,count}, ordered by count descending then code bytes ascending. A document SHALL count once per distinct code, so language counts may overlap and SHALL NOT be added to infer a total. When an exact dimension object exists, an omitted code SHALL mean zero in that base, unlike a missing/null dimension.

#### Scenario: multi-language and unknown coverage
- GIVEN a base document with en/fr, another with en and one with no code
- WHEN counted
- THEN en counts two, fr one, unknown one and the base totals count three documents

### Requirement: Exact year distribution
A year facet SHALL contain scope, strong_total, weak_total, unknown, min, max and buckets. Min/max SHALL be the known year extent or null when no known year exists. Unknown SHALL count base documents without a known year. Nonempty buckets SHALL be inclusive {min,max,count}, sorted ascending, aligned as 1..9, 10..19 through 9990..9999, at most 1000 buckets. Bucket counts SHALL sum to base total minus unknown. Clients SHALL use returned bounds rather than assume bucket width.

#### Scenario: boundary decades
- GIVEN known years 1, 9, 10, 1979, 1980, 9999 and an unknown
- WHEN counted
- THEN correct bounded decades and extent are returned, with unknown excluded from bucket sums

### Requirement: Runtime facet work limit
Library Config SHALL expose --library-facet-max-docs N outside rebuild Settings, provisionally defaulting to 1000000; zero SHALL be allowed. Changing it SHALL NOT invalidate a generation. A requested dimension SHALL be exact if and only if every selected tier of its base has at most N documents; otherwise that dimension SHALL be null with no partial counts. The response SHALL echo N as facets.limit. Known current-answer sizes SHALL skip already over-limit passes. Wider bases SHALL stop after threshold excess with a reserved internal sentinel, mapped only to null; other index errors SHALL remain 500. Collection SHALL respect live-document bits and share per-pass counts across segments/threads. The limit SHALL bound collected matches, not postings traversal, OS memory, CPU time or host capacity.

#### Scenario: tier threshold boundaries
- GIVEN base strict and optional weak tiers at N-1, N or N+1 documents
- WHEN requested with single or multiple search threads
- THEN equality remains exact, any selected tier above N yields null and no partial distribution is served
- AND N=0 returns exact empty bases but null for a nonempty tier

### Requirement: Shared facet execution and parity
Facet work SHALL run after successful hydration under the same admission permit, acquired reader and Edition as ranking, without catalogue chunk reads or added concurrency. Budget failure SHALL skip facets and discard partial page/context. Facets SHALL be independent of offset/limit, including depth answers. Equivalent dimension base states MAY share passes; at most four non-scoring base-tier passes SHALL be used. The selection implementation SHALL leave frozen ranking.rs unchanged and use its constants. For unfiltered dimensions, completed facet tier counts SHALL equal rank's current tier totals; mismatch SHALL return 500 rather than misleading counts. An independent offline oracle SHALL compare all filtered totals, mediatype counts and dimensions, including strong/weak sparse boundaries, unknowns, multiple languages and click-through properties.

#### Scenario: parity and shared limits
- GIVEN an acquired request whose facet base equals the current answer
- WHEN counting completes or parity is deliberately violated
- THEN matching totals produce page-independent facets and mismatch returns 500
- AND a budget response contains no library object and does not run extra facet work

### Requirement: Normalization-compatible facet generations
Canonical query codes SHALL remain exact comparisons with no query-time aliases. Normalization version 2 generations SHALL derive language codes from the verified full two-letter source. Incompatible normalization generations SHALL NOT open, publish or serve. Rebuild SHALL use unchanged source rows and change paging identity without a new acquisition sweep. Temporary library unavailability SHALL retain the existing explicit title-retry protocol; rollback can also require rebuilding. Local broad-query measurements SHALL record corpus, matched/visited tier counts, settings and rank-only versus facet wall time, without claiming production fit; representative upgrade/rollback/load remains release verification.

#### Scenario: alias rebuild and rollback
- GIVEN a verified normalization-1 generation and unchanged source containing fre/fra/French/fr
- WHEN a normalization-2 binary starts
- THEN the old generation is refused and rebuilt, canonical fr filters/facets agree with the oracle, and identity changes
- AND rollback to a binary requiring normalization 1 cannot serve the incompatible generation as if current
