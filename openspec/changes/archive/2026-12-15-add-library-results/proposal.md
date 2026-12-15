# add-library-results

> **ACTIVE BUILD**

## Why
Readers need to find editions from creator and title clues and distinguish matches using the accepted library HTTP projection.

## What
- Add library-discovery website behavior: explicit library default, unsigned context, safe retry and stable pagination.
- Preserve signed record links, exact precedence and every hall.

## Impact
- Capabilities: ADDED library-discovery
- ADRs: none

## User journey & surfaces
From the existing search box, search author and title, read one blended list with creator/year/language and term evidence, then open the correct edition. Page with the returned identity. Genuine empty results offer fewer clues; unavailable or incompatible servers offer explicit title retry; busy, budget and depth remain distinct. Generation changes restart page one. Exact lookup explains metadata-filter bypass. Existing keyboard navigation and signed magnet links remain usable.

## Preparation
Reconciled .7 commits 187c94d/0d9cc6e, handoff.md, example-response.json and serve-http delta with src/lib/indexer/catalog.ts and search page. Contract is still valid. Root grant and explicit builder resume authorize change rigor and new library-discovery capability; no external design/advise required. No deploy, fold, push, filter controls or backend edits.

## Out of scope
- Language/year controls: indexer-2h4.10.
- Facets and aliases: indexer-2h4.9.
- Production release checks: indexer-2h4.11.
