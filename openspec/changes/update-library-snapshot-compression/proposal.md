# update-library-snapshot-compression

> **ACTIVE BUILD**

Activated by the owner on 2026-12-15 ("start w 2"), bead indexer-oim.

## Why

A library snapshot costs 819 bytes a row for short fields and 1,064 with
descriptions: 75 GB and 97 GB for the catalogue, and the sweep's page spool
doubles that until the snapshot is sealed. The catalogue VM has 18 GB and
23 GB free. zstd level 3 measured 77 and 143 bytes a row on 2,023,904 real
rows ([finding](../../../docs/spikes/library-scale/finding.md)).

## What

- `ingest-crawler`: snapshot version 2 stores the same row stream as one zstd
  stream in `<sweep>.jsonl.zst`. The digest still covers the uncompressed
  stream, so identity does not depend on the compressor. Head `bytes` is the
  stored file length.
- `ingest-crawler`: spooled pages are stored zstd-compressed. The spool chain
  still hashes uncompressed page bytes.
- Readers keep opening version 1 snapshots. The crawler writes version 2 only
  and refuses to resume a version 1 checkpoint.
- `index-server` reads either version through the same reader. An index built
  from a version 1 source does not serve against a version 2 head of the same
  lineage: library mode answers 503 with the title retry until the rebuild
  publishes. No production version 1 source exists.

## Impact

- Capabilities: MODIFIED `ingest-crawler` (Library atomic snapshots, Library
  resume and lineage)
- ADRs: none

## User journey & surfaces

No new UI because the outcome reaches the operator through the existing
`index-crawler library` command and `index-server serve --library`; flags and
output lines are unchanged.

## Out of scope

- Index generation size and the second generation held during refresh:
  indexer-oim (disk) and indexer-26s.
- A compact row encoding. zstd already removes the repeated field names.
- Descriptions that arrive as arrays: indexer-68h.
