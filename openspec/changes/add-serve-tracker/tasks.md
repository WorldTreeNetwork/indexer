# Tasks

- [ ] `tracker` module: config, swarm table, membership cache, bencode, HTTP announce/scrape, UDP BEP 15
- [ ] Plug-in: `Config.tracker` + `TrackerArgs`, one `.merge` in `app::router`, one `spawn` in `app::start`, `ConnectInfo` on the HTTP server, `note_adopted` on manifest swap
- [ ] `AppState::register_tracked_infohash` / `unregister_tracked_infohash` and Torznab magnet fallback
- [ ] Integration tests on real sockets: two peers, scrape, expiry, refusal, connection-id rules, caps, reload, magnets
- [ ] `cargo test -p index-server` and `cargo clippy -p index-server --all-targets -- -D warnings` green, including the existing 43 tests
