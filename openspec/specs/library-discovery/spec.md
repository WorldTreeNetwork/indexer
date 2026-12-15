# library-discovery Specification

## Purpose

The website's library search: how readers find editions from creator and title clues over the library HTTP projection, with signed records authoritative for identity and links, bounded unsigned context shown as text, explicit recovery, and stable paging.

## Requirements

### Requirement: Website library discovery
The website SHALL explicitly request library mode by default and verify the mode echo. It SHALL show one blended list using signed records for identity, title and download links, joining unsigned context only by identifier. It SHALL label unsigned creator, year, language and normalized term/field evidence, render all values as text, and show missing metadata explicitly without per-result metadata requests.

#### Scenario: distinguish editions
- GIVEN creator and title clues
- WHEN library search returns strong and weak results
- THEN one ranked list shows bounded unsigned context and weaker-match evidence while signed links remain authoritative

### Requirement: Explicit recovery and paging
The website SHALL distinguish empty results from unavailable, incompatible, busy, budget and depth responses. Title retry SHALL remove mode/year/language/identity, restart offset zero and disclose lost filters. Paging SHALL retain policy/generation/page_identity together and send identity for subsequent pages; generation changes SHALL discard old results and restart page one. Pagination SHALL use offset/total despite dropped records. Exact answers SHALL explain year/language bypass. All halls SHALL remain navigable; missing counts SHALL NOT appear as zero or filtered totals as All totals.

#### Scenario: retry and generation
- GIVEN a library outage or changed generation
- WHEN the reader retries titles or receives generation truncation
- THEN title retry is explicit and unfiltered, or library paging restarts at zero without mixing generations

#### Scenario: accessible halls
- GIVEN missing counts and keyboard navigation
- WHEN a reader chooses any hall
- THEN every hall remains available without fabricated destination counts

### Requirement: Shareable library filters
The website SHALL support language codes and inclusive year Y, LO-HI, LO- and -HI filters alone or together on nonblank library queries. Applied filters SHALL live in shareable URLs, restore on back navigation, survive paging, sorting and hall navigation, and be clearable from empty or failed results. Applying or clearing filters SHALL reset page and identity. Blank inputs SHALL be omitted. Blank or punctuation-only browse SHALL NOT send metadata filters. Exact results SHALL disclose filter bypass. Title retry SHALL remove metadata constraints, facets and identity and restart offset zero.

#### Scenario: constrained discovery and recovery
- GIVEN astronomy results
- WHEN a reader applies language and year, shares the URL, navigates back or clears constraints
- THEN the URL restores applied constraints, library requests carry them, and changes restart at the first page

### Requirement: Honest optional filter distributions
The website SHALL request facets=language,year on library queries and keep manual controls usable without counts. It SHALL distinguish zero counts, unknown metadata and unavailable distributions. Per-dimension distributions SHALL be labeled as matching scopes with only that dimension removed, not destination totals; language counts may overlap and filters may change blending. Missing counts SHALL NOT disable filters or fabricate zeros or All destination totals.

#### Scenario: missing distribution
- GIVEN absent or null facet dimensions
- WHEN the reader enters or clears a supported filter
- THEN filtering remains possible and the interface identifies unavailable counts without implying zero results
