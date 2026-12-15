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
