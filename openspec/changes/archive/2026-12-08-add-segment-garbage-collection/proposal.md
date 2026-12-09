# add-segment-garbage-collection

> **ACTIVE BUILD**

**Rigor:** change

Authority: GRANT on indexer-a16. Node indexer-4m3. DECISION 4 on that bead
is the contract. Preparation 2026-12-08: the decision still matches the
data directory, and the publish lock is added only to close a race the
grace period does not.

## Why
Each full crawl installs a new base and leaves the previous base's pack
files in `<data>/segments` (about 19.5 GB per whole-archive crawl). Rollup
leaves superseded delta packs the same way. Nothing deletes them, because a
running server may still have an old pack mapped and a crawl may be writing
a new one.

## What
- Capability `serve-http`.
- `index-server gc` is an explicit operator command. `serve`, `full`,
  `refresh`, and `rollup` do not call it.
- It verifies the installed manifest with `--publisher-key` and refuses,
  deleting nothing, when that verification fails or the publisher lock is
  held. When the data directory or the installed manifest is missing, it
  refuses before creating either the directory or the publisher lock.
- It considers only regular files and symlinks that are direct children of
  `<data>/segments`. A file the manifest lists (`segments/s{seq:020}.seg`
  for a listed sequence) stays. Any other child whose modification time is
  older than `--grace` (default 24 hours) is eligible.
- The default is a dry run: print each eligible path and its byte size, and
  the total, and delete nothing. `--delete` is required to unlink them.
- It does not modify the manifest, the search index, the publisher lock, or
  any path outside `segments/`.

## Impact
- Capabilities: ADDED `Segment garbage collection` on `serve-http`
- ADRs: none

## User journey & surfaces
No new UI because an operator runs `index-server gc` against a data
directory `index-server serve` already uses. Working: a dry run lists old
unreferenced packs and their bytes; `--delete` removes those files and
leaves the installed packs. Failed: a bad publisher key, a missing
manifest, or a held publisher lock exits non-zero and deletes nothing.
Empty: a directory whose every segment file is listed, or whose leftovers
are newer than the grace period, lists nothing. Off: the server and the
crawler never collect on their own.

## Out of scope
- Mirror mode (`indexer-guw`), except that this command's shape is one a
  mirror can run between editions: data directory, publisher key, no
  signing key.
- Deleting search-index generations under `<data>/search`.
- A retention of "current plus previous edition" beyond the grace period.
- Running the command against the production catalogue.
