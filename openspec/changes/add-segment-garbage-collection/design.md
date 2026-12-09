# Design

DECISION 4 (indexer-a16) settled the operator shape. This file records the
gate order that decision left to the implementation.

## Gate order

One order for dry run and `--delete`:

1. Take the publisher lock. If it is held, exit non-zero and delete nothing.
2. Read `manifest.ixsm` and verify it with `--publisher-key`. On failure,
   exit non-zero and delete nothing. The lock is released on the way out.
3. The referenced set is the pack path of each segment sequence the verified
   manifest lists. Nothing else in the directory is referenced.
4. A direct child of `segments/` is eligible when it is a regular file or a
   symlink, its name is not in that set, and its own modification time
   (not a symlink target's) is strictly older than `--grace`.
5. Dry run prints the eligible list and exits zero. `--delete` unlinks those
   paths while the lock is still held, and does not follow a symlink.

The grace period is what keeps a pack a running server may still open, and
a pack a crawl just wrote. The lock is what keeps a publisher from adopting
an old unreferenced pack into a new manifest while this command unlinks it.
Grace alone does not close that race. The lock is not held by `serve`.

## What stays true

| Path | Dry run | `--delete` | Bad key or held lock |
| --- | --- | --- | --- |
| Listed pack | kept | kept | kept |
| Old unreferenced child | listed | unlinked | kept |
| Child newer than `--grace` | kept | kept | kept |
| `manifest.ixsm`, `<data>/search`, `.publish.lock` | kept | kept | kept |

## Mirror

`indexer-guw` is not built here. Its follow loop already publishes under
this same lock and can run `gc` between editions. The command needs the
publisher public key, not the signing key, and it will not remove a pack
the installed manifest still lists.
