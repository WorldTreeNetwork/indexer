# Facet direction

## Decision 11 (orchestrator)

Adopt D1 and D2. Each requested dimension describes the blended answer with that dimension alone cleared. Report its own strong and weak totals. Filtered ranking counts stay unchanged. No post-click totals are promised. Use opt-in facets and a runtime per-tier matched-document threshold, provisionally 1,000,000. Measure locally and lower if indicated. This is not a production sizing claim. Over-limit null means unavailable counts, never zero. Keep manual filtering and clearing possible without counts. Test counts and bounds against the oracle, including sparse blends.

## Decision 12 (orchestrator)

Adopt D3–D6 with bounded diagnostics. Use exact canonical query codes. Normalize Archive language values at index time using the full two-letter set with verified source and provenance, including bibliographic and terminologic aliases. Verify data reuse terms before vendoring and report any blocker. Preserve unknowns. Keep bounded unmapped diagnostics in the internal payload, aggregate counts only in logs, no raw values in HTTP or logs. Version normalization and rebuild from the unchanged source. Do not serve incompatible generations. Document temporary title retry and rollback costs for release verification. No live migration or deployment.
