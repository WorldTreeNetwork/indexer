# Tasks

- [x] Crate `crates/index-crawler` (lib `index_crawler`, bin `index-crawler`) depending on `index-server`; no edits under `crates/index-server` or `crates/index-format`
- [x] Scrape client: URL, field list, min interval, User-Agent, no-cache headers, 429/5xx backoff with Retry-After, bad-page rejection
- [x] Normalize: skip missing btih, drop `fav-*`, sort collections, truncate to `chunk_size - 5`; reject a page that repeats or rewinds an identifier
- [x] State directory checkpoint (pages fsynced before cursor advances) and external sort under `--sort-budget`
- [x] Emit through `Publisher`: one pack per segment, lock held only for emit and install, seq high water, crash tmp removal, resume matches a clean run
- [x] `full` rewrite manifest, shrink guard (`--min-percent` default 90, `--allow-shrink`), `refresh` append-only upsert delta, empty refresh installs nothing
- [x] `rollup` of the delta suffix via `compact`, automatic when delta count >= `--rollup-after` (default 8)
- [x] Signing key from `--signing-key` or `INDEX_SIGNING_KEY_FILE` (32 raw bytes); never written to data or state; never logged
- [x] Tests against a local server only: kill/resume byte-identical packs, refresh picks up a new item, skip/drop/truncate, replayed page 1 is not spooled, shrink guard refuses 8/10 and allows 9/10, `total` is ignored, lock not held during fetch, rollup keeps the base
- [x] `cargo test -p index-crawler` and `cargo clippy -p index-crawler --all-targets -- -D warnings` green
