## ADDED Requirements

### Requirement: Segment garbage collection
`index-server gc` SHALL be the only command that unlinks a pack file at
its published name, and `serve` SHALL NOT run it. The command SHALL refuse,
creating neither the data directory nor the publisher lock, when the data
directory or the installed manifest is missing. Otherwise it SHALL take the
publisher lock for the data directory and SHALL exit non-zero, deleting
nothing, when that lock is already held. It SHALL read the installed
manifest and SHALL exit non-zero, deleting nothing, when the manifest is
missing or does not verify with `--publisher-key`. While the lock is held
it SHALL treat as referenced only `segments/s{seq:020}.seg` for a sequence
the verified manifest lists. It SHALL consider only regular files and
symlinks that are direct children of `segments/`. A child is eligible when
it is not referenced and its own modification time is strictly older than
`--grace` (default 24 hours). The command SHALL NOT follow a symlink. With
no `--delete` it SHALL print each eligible path and its length in bytes,
print the count and the total bytes, delete nothing, and exit zero. With
`--delete` it SHALL unlink exactly the eligible paths and print the same
totals for what it unlinked. It SHALL NOT modify the manifest, a referenced
pack, the publisher lock, the search index, or any path outside `segments/`.

#### Scenario: dry run lists an old leftover and deletes nothing
- GIVEN a fixture data directory and an extra file in `segments/` whose modification time is older than the grace period
- WHEN `gc` runs without `--delete`
- THEN stdout lists that file and its byte length, the file is still there, and the manifest and its packs are unchanged

#### Scenario: delete removes only the old leftover
- GIVEN the same directory
- WHEN `gc` runs with `--delete`
- THEN the extra file is gone, a listed pack is byte-identical, and the manifest is byte-identical

#### Scenario: a young leftover stays
- GIVEN an unreferenced file in `segments/` newer than the grace period
- WHEN `gc` runs with `--delete`
- THEN that file remains

#### Scenario: a bad key deletes nothing
- GIVEN a fixture data directory and an old unreferenced file in `segments/`
- WHEN `gc` runs with `--delete` and a publisher key that does not verify the manifest
- THEN the process exits non-zero and the file, the packs, and the manifest are unchanged

#### Scenario: paths outside segments stay
- GIVEN a file under `<data>/search` and the manifest file
- WHEN `gc` runs with `--delete` against a directory that also has an old unreferenced segment file
- THEN the search file and the manifest remain
