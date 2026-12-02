# Load

`index-load` builds a seeded synthetic index, starts `index-server` on loopback, and writes a report.

Thresholds, sizes, the open-loop rule, and the abuse bounds are in [thresholds.md](thresholds.md). They were frozen before the counting run. The counting run writes `report.md` and `result.json` in this directory. Those two files are the first run and are kept. A later run refuses to overwrite `result.json`; pass a new `--out-dir`.

The follow-on (the udp-bad diagnosis, two more default runs, and the capacity sweep) is in [followup.md](followup.md). Raw output is in `run-2/`, `run-3/`, and `sweep/`. The sweep is not pass/fail and does not change the thresholds.

```
cargo build -p index-server -p index-load --release
./target/release/index-load --server ./target/release/index-server --out-dir docs/load
```

The full index of 129,357,278 records was not tested. A larger setting than the default is documented in thresholds.md and is not the counting run.
