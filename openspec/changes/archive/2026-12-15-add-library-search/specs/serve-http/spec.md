## ADDED Requirements

### Requirement: Explicit library HTTP mode and precedence
GET /v1/search SHALL accept mode=library for blended library ranking. Absent, empty or title mode SHALL preserve the existing ten-key title response and its cache behavior. Other mode values SHALL return JSON 400. Torznab SHALL NOT read mode or Edition.library. Library answers SHALL echo mode:library and add a separate library object, or null for exact/hall/empty/busy/budget bypasses. After mode-wide validation below, exact infohash/identifier precedence and type behavior SHALL remain independent of library availability. Valid year/language filters SHALL NOT apply to exact results, indicated by exact plus library:null. After exact misses, no-token queries with supplied year/language SHALL return 400. For valid requests, ordinary halls and empty queries SHALL inherit all existing behavior and field values.

#### Scenario: unchanged defaults and invalid mode
- GIVEN library configured, unconfigured, building or withdrawn
- WHEN title/default search or Torznab runs
- THEN existing response shapes and behavior remain unchanged
- AND unknown search mode returns JSON 400

#### Scenario: outage-safe exact lookup
- GIVEN mode=library with exact identifier and valid year/language filters but no reader
- WHEN searched
- THEN served signed identity resolves under existing type rules, with exact set and library:null indicating those filters were not applied

#### Scenario: no-token filters
- GIVEN an empty or punctuation-only query after exact misses
- WHEN year or language was supplied
- THEN JSON 400 states filters need a query, while unfiltered hall browse stays unchanged

### Requirement: Library validation and cache headers
Following orchestrator Decision 9 in steer.md, every mode=library request SHALL validate the decoded type value before trimming or alias conversion, before exact lookup, hall browse, empty query or ranking; above 128 UTF-8 bytes SHALL return JSON 400. Library SHALL also reject q above 4096 UTF-8 bytes, more than 16 tokenize tokens or 16 analyzed terms with JSON 400 before rank. Library SHALL accept year as Y, LO-HI, LO- or -HI with decimal bounds within 1..9999 and LO no greater than HI. Language SHALL accept 1..32 comma-separated ASCII code items counted before deduplication, each trimmed, case-normalized to lowercase, 1..16 characters drawn from letters, digits and hyphen, then deduplicated in input order. Empty/whitespace-only supplied year/language and empty language-list items SHALL return 400. No alias resolution SHALL occur. Library 200 responses SHALL use Cache-Control:no-cache; all validation 400 responses on mode=library (including offset, limit and token errors), unknown-mode 400 and unavailable 503 responses SHALL use no-store. JSON 400 SHALL have error and no fabricated totals.

#### Scenario: invalid bounds and filter edges
- GIVEN oversized type/query, excessive terms, malformed or reversed years, empty year/language or an empty language-list item
- WHEN library mode validates
- THEN JSON 400 is returned with no-store and ranking is not invoked
- AND oversized decoded type is rejected even on exact, hall or empty requests, including padded aliases and multibyte values; values of exactly 128 bytes pass that bound
- AND valid uppercase codes are echoed lowercase, never interpreted as aliases

### Requirement: Library unavailable discriminator and retry
Ranked library requests without a usable reader SHALL return no-store JSON 503 with error:library_unavailable, mode:library, advisory reason:not_configured/not_ready/stale, retry:title and x-manifest-sequence of the pinned Edition. The body SHALL NOT contain records, total or counts. No silent title fallback SHALL occur. Clients SHALL omit unused year/language parameters rather than send blank form values. Client title retry SHALL remove mode/year/language/identity and restart at offset 0, disclosing that title ranking lost those filters. Deployed gateway behavior remains release verification.

#### Scenario: outage differs from zero
- GIVEN no configured, ready or compatible unexpired reader
- WHEN a nonexact token query requests library mode
- THEN JSON 503 is returned while title remains available, distinct from a successful empty result and 200 busy/budget/depth

### Requirement: Library paging identity and answer values
Ranked library responses SHALL expose library.policy, generation, page_identity derived from both, source_generation, normalized filters, strong_total, weak_total and context. Success, depth and generation-mismatch responses SHALL set ranked:true, total_is_lower_bound:false and search_sequence to the library reader catalogue sequence. A supplied identity mismatch SHALL return 200 before admission with no records, total:0, empty counts, truncated:generation and current library identity with zero tier totals and empty context. Equal identity SHALL run normally. Identity covers ranked order, not hydration snapshot changes; a client SHALL restart when identity changes.

#### Scenario: mismatch and stable pages
- GIVEN a supplied paging identity
- WHEN it differs from current policy/generation
- THEN generation truncation occurs without admission
- AND equal-identity pages concatenate in deterministic order without duplicates, subject to served-record drops

### Requirement: Shared library admission depth and chunk limits
Library SHALL use the existing shared admission pool, retaining the permit inside one blocking closure through acquisition, ranking, hydration and explanation despite disconnect. Shared search chunk budget SHALL cover all served-record hydration. Busy/budget answers SHALL discard partial work and use no records, total:0, empty counts, ranked:false, total_is_lower_bound:false, search_sequence:null, library:null and truncated:busy or budget. Depth SHALL be min(configured search depth,10000), with overflow-safe empty page, exact generation totals/counts and truncated:depth. Limit SHALL default to 25 and cap at 100. Every rank validation bound SHALL become 400 rather than 500.

#### Scenario: depth and budget
- GIVEN requested depth beyond the bound or hydration exhausting its chunk budget
- WHEN library search executes
- THEN depth has exact totals with an empty page and truncated:depth, while budget discards partial rows/context and returns the prescribed budget response

#### Scenario: admission lifetime
- GIVEN a blocked admitted library request and disconnected client
- WHEN another query uses the same admission pool
- THEN it cannot reuse that permit until ranking/hydration/explanation finish

### Requirement: Verified library hydration and bounded unsigned context
One Edition SHALL supply snapshot and reader for the entire request. Reader acquisition SHALL enforce ADR-006 proof/lag. Ranked ids SHALL hydrate only from that snapshot and require served type equality and Hit::binds. Missing/deleted/retyped/rehashed hits SHALL drop without refill. Decode/index corruption SHALL return 500. records SHALL contain signed fields only. Separate library.context SHALL contain one identifier-keyed entry per returned record, same order, with tier (strong or weak), metadata (bound, absent or mismatch), up to three creators capped at 128 UTF-8 bytes each plus creators_truncated, nullable year, language codes and at most 16 matched entries. Tier SHALL use absolute rank offset+i before any dropped hit, compared to strong_total. Matched entries SHALL contain normalized request term and fields from the closed set title, identifier, creator, subject, description, year; title_plain SHALL collapse to title. Typed year SHALL be reported only when the four-digit term matches the bound year. Unmatched weak clues SHALL have empty fields. No prose snippet, raw description, subject values or raw date/language strings SHALL be returned. Missing/unbound metadata SHALL have no creators/languages and null year. Dropped hits SHALL NOT change generation totals/counts.

#### Scenario: stale identity cannot override downloads
- GIVEN a trailing hit whose served infohash changed
- WHEN hydrated
- THEN hit/context are absent without refill and unsigned fields cannot override signed identity, title, size, type, collections or download links

#### Scenario: term evidence without snippets
- GIVEN a bound description-only match and an unbound title match
- WHEN returned
- THEN bound context reports normalized term/description field without document text, unbound context has no metadata values, and creator display obeys caps

### Requirement: Library filtered count semantics
Year/language/type dimensions SHALL combine with AND and language values with OR, excluding unknowns when filtered. Both tiers SHALL obey every supplied filter. Following orchestrator Decision 10 in steer.md, every ranked library object SHALL echo library.filters with all three keys: type is null for absent, blank or all, empty string for unclassified, otherwise the trimmed type; year is null when absent or an object with inclusive integer min and max (single Y sets both to Y, LO- sets max to 9999, -HI sets min to 1); languages is the lowercase deduplicated input-order array, empty when absent. total, strong_total, weak_total and counts SHALL describe the fully filtered generation set, with tier totals and counts each summing to total. Title/hall count contracts SHALL remain unchanged. Missing hall counts SHALL NOT imply zero or an All total; all hall navigation remains available. Self-excluding facets and aliases remain .9.

#### Scenario: filtered sparse ranking
- GIVEN combined year/language/type filters and fewer than ten filtered strict hits
- WHEN library ranking runs
- THEN both tiers obey all filters and counts describe only that selected filtered set

#### Scenario: normalized filter echo
- GIVEN type=unclassified, year=1979- and language=EN,en,AR
- WHEN a ranked library object is returned
- THEN filters is {"type":"","year":{"min":1979,"max":9999},"languages":["en","ar"]}
- AND absent year/language yield null and an empty array; more than 32 input language items is rejected even when deduplication would shorten them
