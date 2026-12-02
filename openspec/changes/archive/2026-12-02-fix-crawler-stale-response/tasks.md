# Tasks

- [x] Record the spike in `docs/spikes/ia-scrape-stale-response/finding.md`
- [x] Fields token on every scrape URL, including each rejection attempt; `count` stays the page size
- [x] Reject a page that fails a checkable query clause, including a refresh date bound, and do not spool it
- [x] Fake server replays another query's first page to `refresh`, to `full`, and mid-crawl; a matching page still publishes
- [x] `cargo test -p index-crawler` and `cargo clippy -p index-crawler --all-targets -- -D warnings`
