# Verification

- Focused Vitest: 27 tests pass across catalog, search URL, Chromium search page and ResultRow coverage. Covers explicit mode, old-server rejection, outage, retry reset, stable identity URL, generation restart, safe metadata display, signed links and available halls.
- bun run check: zero errors/warnings.
- bun run build: static production build succeeds.
- ESLint on all changed frontend files and git diff --check pass.
- Browser preview at local dev search used committed .7 example-response.json as an in-browser network fixture. Confirmed one blended list, weaker match explanation, literal `<b>Alice</b>` with no b element, correct signed item/magnet destinations and all 11 hall links. No per-result metadata API calls were added; existing thumbnails remain.
- Stories added for bound, weaker, absent, mismatch and bound-empty metadata, with literal-text and signed-magnet assertions. Page stories require network mocking; project has no MSW setup, so no fetching page story was added per write-stories guidance. Chromium page tests supply coverage.
- No production request, deployment, fold or push. No independent review required for this change-rigor scope. Human visual review remains optional: bun run storybook, ResultRow Library edition; use /ui-review.

## Downstream

The frontend SearchQuery now carries optional title retry mode and paging identity. Library wire state stays together in CatalogSearch.library. Year/language controls remain .10; add parameters there, omit blanks and clear identity on any changed query/filter. library counts are filtered and cannot supply an All destination total. HTTP mismatch restarts page one.
