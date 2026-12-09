# Tasks

- [ ] `index-server gc` plans and, only with `--delete`, unlinks eligible segment files
- [ ] Refuse when the manifest does not verify or the publisher lock is held, and delete nothing in either case
- [ ] Tests on a fixture: dry run lists bytes and deletes nothing; `--delete` removes an old unreferenced file; a young file, a listed pack, the manifest, and a search file stay; a bad key deletes nothing
- [ ] Name the command in `deploy/catalog/README.md`
