# Tasks

- [ ] `src/torznab.rs`: `/api` dispatch, params, caps, RSS writer with XML escaping, magnet builder, category table and family filter, errors 200/201/202/900
- [ ] `TorznabConfig` on `Config` (+ `Default`), `TorznabArgs` flattened into `ServeArgs`, one `.merge` in `app::router`
- [ ] `state.rs`: thread-local chunk budget in `PackSource`; directory pre-load at adoption; search semaphore on `AppState`
- [ ] pubDate from manifest `created_unix` (RFC 2822, no new dependency)
- [ ] Integration tests over HTTP: caps shape, every spec scenario, parsed with a real XML parser (dev-dependency) and checked for the Torznab namespace and attrs
- [ ] `cargo test -p index-server`, `cargo clippy -p index-server --all-targets -- -D warnings` green
