# update-hall-browse

> **ACTIVE BUILD**

## Why
Home hall links currently lead to an empty search prompt instead of records.

## What
- Use the existing Torznab edition feed for empty queries with a mediatype filter.
- Render those records and pagination on the search route.
- Keep empty queries without a filter as the search prompt.

## Impact
- Capabilities: MODIFIED serve-http
- ADRs: none

## User journey & surfaces
From home, choose Texts and see texts in newest catalogue edition order. Page through them, enter title words to search, or choose All media with no words to return to the prompt. An empty hall shows the existing empty result state; a failed request shows the existing failure state.

## Preparation
Node indexer-eap.1 has no dependencies. Root indexer-eap explicitly grants preparation and activation of this contract. Node notes are the steer: empty q with type uses the Torznab edition feed; no type keeps the prompt. Checked search.rs and search/+page.svelte against serve-http Title search as JSON; contract revised only for filtered empty q. No scope expansion.

## Out of scope
- Creator, year, description and collection search.
- Shared components, global styles, deployment and folding.
