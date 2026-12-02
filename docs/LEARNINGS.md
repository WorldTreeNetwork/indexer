# Learnings

Hard-won facts, one dated line each. Newest at the bottom.

- 2026-12-02 The Internet Archive holds 129,357,278 items, about 15.6 GB of records and about 19 GB of index (estimate), not "low GB": nothing may assume the index fits in RAM or that a browser holds all of it, so a browser is always a sparse peer (indexer-7kz FACT 4, `docs/spikes/ia-btih-scrape/finding.md`).
- 2026-12-02 Measured: a full 4,194,304-entry segment build peaks at about 221 MiB heap and stores 139 B per record, so the default segment cap bounds builder memory well below the full index (indexer-7kz FACT 8, `docs/spikes/scale-129m/finding.md`).
