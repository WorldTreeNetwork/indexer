# Design

## Stored form

Version 1: `snapshots/<sweep>.jsonl`, the magic line then one JSON row per line.
Version 2: `snapshots/<sweep>.jsonl.zst`, the identical byte stream as a zstd
stream written at level 3 by one thread.

| | Version 1 | Version 2 |
|---|---|---|
| Head `version` | 1 | 2 |
| Head `file` | `<sweep>.jsonl` | `<sweep>.jsonl.zst` |
| Head `bytes` | file length | file length (compressed) |
| Head `sha256`, `rows` | uncompressed stream | uncompressed stream |
| Written by this crawler | no | yes |
| Read | yes | yes |

## One order for every open

1. Read and parse the head; refuse an unknown version or a file name that is
   not the one the version dictates.
2. Open the file once; refuse a length that differs from `bytes`.
3. Decode the whole stream from that handle: magic, per-row bounds, strict
   identifier order, digest and count. A decode error is corruption.
4. Only then rewind the same handle and yield rows.

Each row read stays bounded by the existing row limit applied to decoded
bytes, so a hostile stream cannot make one row unbounded. Total decoded size
is not bounded; rows are streamed and never held.

## Spool

`pages/NNNNNNNN.json.zst`. The checkpoint chain and the seal-time check hash
the decoded page bytes, so the chain value for a given page is what version 1
computed. Decoding a page is bounded at the existing 128 MiB spool limit.

## Checkpoints

`sweep.json` carries the format version. A version 1 checkpoint names
uncompressed pages; mixing forms in one sweep is not supported. Resume
refuses it and names the remedy: finish with the older binary or start in a
clean directory. No production sweep exists.

## Cost

zstd level 3 compresses several hundred MB/s and decodes faster than the JSON
parse that follows it; a sweep is paced by the Archive at about nine seconds
a page.
