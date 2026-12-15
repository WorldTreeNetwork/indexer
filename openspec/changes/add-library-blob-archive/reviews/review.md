# Review

READER: fresh-context Claude subagent (same family as the author), read-only, 2026-12-15

Verdict: **accept**

1. No total or read timeout: a door that stays connected and never answers hangs archive or restore.
2. A parseable `archive.json` with a non-base58 hash made the door answer 400 and archive fail instead of re-deriving.
3. A failed rename, directory sync or head write can leave the temporary or unheaded snapshot behind. These are I/O failures, not refusals.
4. The door client was built after the sweep and outside the retry hint.
5. Archive and restore take no writer lock; a sweep starting mid-archive leaves a record for the old head, which is rechecked against sweep and digest.
6. Untested SHALLs: refusal on a checkpoint or page spool, `library --blob-door` failure, and "refused before any snapshot is fetched".

Found sound: the door contract (HEAD 200/404, PUT success codes, streamed file body with length); restore path safety, bounds and verification before head install; idempotence and durable record; unchanged `library` path.
