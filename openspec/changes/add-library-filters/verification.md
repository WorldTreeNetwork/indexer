# Verification and handoff

## Results
- Focused Vitest: 38 tests pass in catalog.spec.ts, search-url.spec.ts, LibraryFilters.svelte.spec.ts and search/page.svelte.spec.ts. Chromium covers controls, validation, empty recovery, exact bypass and preserved hall URLs. Client tests cover each dimension alone/together, opt-in facets, omitted blanks/browse/title parameters, response fixture consumption and reset/round-trip semantics.
- bun run check: zero errors and warnings.
- bun run build: static production build passes.
- ESLint on all changed frontend files and git diff --check pass.
- Storybook stories added for combined filters, zero/unknown, missing/null counts, loading, outage, blank browse, title retry and invalid ranges. SearchBar and Pagination have filter/title stories. No fetching page story: no MSW setup; browser component tests cover the page.

## Browser journey
Local Vite browser used example-response.json as a network fixture. The signed record/context portion is copied from committed .7 example; facet portion follows .9 facets.rs wire schema and is synthetic. It is not a captured deployed answer.

Searched astronomy, applied en alone, 1900-1999 with en, removed language to check year alone, then used browser back to restore both inputs from the shared URL. Requests explicitly used library mode and facets=language,year; filter changes had offset=0 without identity. Set 2000-2001 against the fixture empty case, confirmed real empty text and clear link, cleared filters and recovered rows with no year/language request parameters. At 390px width both labeled fields fit inside the viewport; desktop and narrow layouts use existing stone/ink/gilt styling. Existing signed links and hall navigation remain intact. No production calls or per-result metadata fetches added.

## Downstream and limits
- Manual two-letter canonical language codes and inclusive/open year syntax remain usable without optional facet counts. There is no language alias expansion in the UI. Counts distinguish absent/null from exact zero; unknown is missing/unrecognized metadata, not a selectable language.
- Each distribution clears only itself. Counts are not post-click destination totals. Facet source scopes and tier totals remain intact in CatalogSearch.library; mediatype counts remain fully filtered, with no fabricated All count.
- URL values are the applied state. Filter submit/clear resets page and identity; page-size forms retain constraints and reset offset. Sorting/paging/halls preserve constraints. Blank/punctuation browse and title requests omit metadata parameters; exact answers disclose bypass.
- Normalization rebuild/rollback, deployed gateway, representative serving load and population/host fit are .11; no live backend or production integration claimed.
- Human visual review optional: bun run storybook, LibraryFilters and related SearchBar/Pagination stories. Use /ui-review. No mandatory EYES boxes added.
