# Tasks

- [ ] Refuse a first `full` below `--min-records` before any pack is written, and leave a later `full` to the percent guard
- [ ] Add `index-crawler pubkey` and print `publisher-key <64 hex>` after an install
- [ ] Tests: floor refuses 2 against 3 and allows 3; floor ignored at 9 against an installed 10; omitted floor still publishes 1; pubkey and a publish print the same line; the 32 secret bytes are not printed; 8 against 10 still refuses
