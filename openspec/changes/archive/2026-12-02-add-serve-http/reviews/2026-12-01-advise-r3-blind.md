# Round 3 independent take

1. Pin signature verification and monotonic manifest freshness to the trusted publisher key.
2. Pin one publication transaction spanning installed-state inspection, pack checks, and manifest replacement.
3. Refuse concurrency that lets an older publisher overwrite a newer installed manifest.
4. Pin immutable published pack identities because mapped bytes and cached verification depend on them.
5. Check existence and exact length even when an installed descriptor permits skipping chunk hashes.
6. Refuse publication on corrupt pre-existing packs; repair missing packs only through verified source reads.
7. Preserve stream-order chunk occurrences and final padding; repeated roots must not collapse pack positions.
8. Keep zero-copy HTTP verification separate from Index's copying, clear-when-full verified lookup cache.
9. Preserve snapshot ownership and serialized reload adoption across manifest swaps and in-flight responses.
10. Accept serialized publication as a throughput tradeoff for a simple enforceable cross-process correctness boundary.
