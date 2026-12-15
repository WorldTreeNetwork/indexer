# Review

READER: fresh-context Claude subagent (same family as the author), read-only, 2026-12-15

Verdict: **accept**

1. An index built from a version 1 source is unavailable, not stale, once a version 2 head of the same lineage lands (`library/mod.rs` `acquire_at` via `store.rs` `source_compatible`). The proposal's wording was inaccurate. Harmless while no production version 1 source exists.
2. A version 1 checkpoint left after head install was refused instead of cleaned up.
3. The reader accepts concatenated zstd frames when decoded bytes and stored length match the head; safe because the digest covers decoded bytes.
4. Two decoders were alive at once in `Reader::from_head`.
5. Test gaps: the older-checkpoint test edits the version field over compressed pages; no test for an undecodable committed page or the decoded page bound.

Checked and found sound: full verification before yield for both versions and file-name pinning; rewind over the shared handle; truncated, empty and trailing-garbage streams fail closed; row and page bounds apply to decoded bytes; uncommitted tail cleanup and refusal before any fetch; encoder finish, fsync, then length.
