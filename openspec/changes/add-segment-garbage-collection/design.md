# Design

DECISION 4 (indexer-a16) settled the operator shape. This file records the
gate order that decision left to the implementation.

## Gate order

One order for dry run and `--delete`:

1. Refuse, creating neither the data directory nor `.publish.lock`, when
   the data directory or `manifest.ixsm` is missing. Otherwise take the
   publisher lock. If it is held, exit non-zero and delete nothing.
2. Read `manifest.ixsm` and verify it with `--publisher-key`. On failure,
   exit non-zero and delete nothing. The lock is released on the way out.
3. The referenced set is the pack path of each segment sequence the verified
   manifest lists. Nothing else in the directory is referenced.
4. A direct child of `segments/` is eligible when it is a regular file or a
   symlink, its name is not in that set, and its own modification time
   (not a symlink target's) is strictly older than `--grace`.
5. Dry run prints the eligible list and exits zero. `--delete` unlinks those
   paths while the lock is still held, and does not follow a symlink.

`--grace` is the file's own age, not the time since a manifest stopped
listing it. A pack written days ago is eligible as soon as the installed
manifest no longer names it. A running server stays safe because it maps
the packs of the manifest it loaded, and a restart reads the installed
manifest, whose packs this command keeps. The lock is what keeps a
publisher from adopting an old unreferenced pack into a new manifest while
this command unlinks it. Grace alone does not close that race. `serve`
does not hold the lock. Run the command on the machine that runs the
crawler: the lock does not cross a virtio-fs mount. `--grace 0` is
allowed. A modification time in the future is never eligible. An unlink
is not synced: a crash can bring a collected file back, and the next run
removes it.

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
