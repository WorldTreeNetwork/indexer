# Tasks

- [x] Item `<link>` and enclosure are the Archive `.torrent` URL; `magneturl` carries `xt`, `dn`, Archive `tr`, extra `tr`, `ws`, and `xs`
- [x] Archive trackers and webseed default as specified; flags replace or empty each; `--torznab-tracker` appends; announce URLs are not copied
- [x] Identifier percent-encoding in the `.torrent` URL and again in `xs`
- [x] Tests for the feed shape, tracker order, cleared flags, encoding, and the dropped announce fallback; scan tests keep `search.enabled = false`
- [x] `cargo test -p index-server` and `cargo clippy -p index-server --all-targets -- -D warnings`
