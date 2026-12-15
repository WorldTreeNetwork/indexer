# Ingestion direction

## Decision 3 (orchestrator)

Use a network-free crates/library-format for the versioned unsigned reader, codec and normalization. The crawler depends on the server already, so the server cannot import this reader from the crawler. Keep signed and peer formats independent. A later move would require updating both consumers.

## Decision 4 (orchestrator)

Use a separate, resumable full sweep with bounded pages and response sizes. Preserve validation, retry and replay guarantees. Support short and explicitly selected prose projections, with bounded source fields and a 4096-byte UTF-8 plain-text description limit. Keep absence and clipping distinct. Bind by identifier and matching btih. Start with an explicit, tested language alias table grounded in the feed, including eng and English, ara and Arabic. Preserve unknowns. Restrict stale-row reuse to the same identity.

Defer delta acquisition until metadata-only watermark behavior is verified. A second walk costs requests but keeps the canonical signed crawl independent. A future delta implementation can extend the versioned reader. No automated production scheduling, placement, capacity approval or deploy. Use local fake-server coverage for pagination and interrupted sweeps. Record unresolved real service and capacity questions for release verification.
