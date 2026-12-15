# Library HTTP direction

## Decision 7 (orchestrator)

Adopt filtered counts for ranked library responses. The frozen policy decides blending after filtering, so a count from another filter state cannot promise a destination total. Keep title and hall contracts unchanged. Preserve navigation to other halls and All even where no count can be displayed. Never turn an absent count into a claim of zero, or a selected hall total into an all-halls total. Reserve separate facet semantics for .9, without changing the ranking freeze.

## Decision 8 (orchestrator)

Adopt the drafted no-store JSON 503 library_unavailable with retry title. A title retry must be clear about lost filters. A genuine empty response, admission failure and outage stay distinct. The local Mjolnir checkout at 2b6aca3d, native/mjolnir_gateway/src/main.rs run_proxy_local, copies backend bytes without interpreting response status. Verify the local route and cite the code during preparation. Deployed gateway behavior remains a release check. No production calls.

Drop stale unbound hits without refill. Preserve exact resolution and existing type behavior even without a reader, with no unsigned context. Exact responses and their client presentation must make clear year and language were not applied. Reject year or language without query tokens after exact precedence with 400. Keep ordinary browsing unchanged. Carry page identity and same-edition binding through the drafted contract.

## Decision 9 (orchestrator, R2-1)

For every mode=library request validate the decoded type value before trimming or alias conversion at step 1, before exact lookup, hall browse, empty query or ranking. More than 128 UTF-8 bytes returns JSON 400 with no-store. Valid requests inherit exact and browse behavior. Default and title mode are unchanged. Include oversized plain, padded alias and multibyte cases at and over the boundary. Use no-store for all library validation errors and unknown mode. Count the language input limit of 32 before deduplication.

## Decision 10 (orchestrator, R2-2)

Whenever a ranked library object is present, library.filters has all three keys. type is null for absent, blank or all, the empty string for unclassified, otherwise the trimmed type. year is null if absent or an object with integer min and max inclusive. Single years set both bounds equal. LO- sets max to 9999 and -HI sets min to 1. languages is the array of lowercase codes deduplicated in input order, empty when absent. Omit unused year and language inputs from requests. Exact and hall responses still use library null.
