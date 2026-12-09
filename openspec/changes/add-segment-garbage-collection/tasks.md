# Tasks

- [x] `index-server gc` plans and, only with `--delete`, unlinks eligible segment files
- [x] Refuse when the manifest does not verify or the publisher lock is held, and delete nothing in either case
- [x] Tests on a fixture: dry run lists bytes and deletes nothing; `--delete` removes an old unreferenced file; a young file, a listed pack, the manifest, and a search file stay; a bad key deletes nothing; a held lock deletes nothing; a missing data directory or manifest creates nothing; a symlink child is unlinked without touching its target; a subdirectory of `segments/` is left alone
- [x] Name the command in `deploy/catalog/README.md`
