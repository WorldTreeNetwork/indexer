# add-library-blob-archive

> **ACTIVE BUILD**

Activated by the owner on 2026-12-15 ("let's use blob door for that thing").

## Why

A sealed library snapshot costs a sweep of about 24 hours to reproduce and
lives on one host drive. Mjolnir's blob door keeps content-addressed blobs
off-host. The sealed snapshot is one immutable 7 to 13 GB file read front to
back, which is what the door is for. Search indexes stay on local disk: they
are memory-mapped and read at random.

## What

- `ingest-crawler`: `index-crawler library-archive --library DIR --blob-door URL`
  uploads the installed snapshot and a small bundle (head plus the snapshot's
  Blake3) and prints the bundle hash. `library --blob-door URL` does the same
  after a completed sweep.
- `ingest-crawler`: `index-crawler library-restore --library DIR --blob-door URL
  --bundle HASH` rebuilds a clean library directory, verifying the snapshot
  completely before installing the head.
- `index-server` is unchanged and never contacts the door.

## Impact

- Capabilities: ADDED `ingest-crawler` (Library off-host archive)
- ADRs: none

## User journey & surfaces

No new UI because the outcome reaches the operator through `index-crawler`
commands; the reader-facing site and the HTTP API are unchanged.

## Out of scope

- Serving or building directly from the door without a local copy.
- Archiving index generations or the signed catalogue.
- Deleting blobs. The door has no delete; old sweeps stay in B2: indexer-oim.
- Access control. The door trusts its overlay network.
