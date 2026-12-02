# index-load report

Result: PASS

Commit under test: `925fcaf328cd3e9684a823ebcb097f8ecd597210`

Command: `./target/release/index-load --server ./target/release/index-server --out-dir docs/load/run-2`

Working tree at report time was dirty:

- `AM .beads/issues.jsonl`

Machine: AMD Ryzen 5 5500U with Radeon Graphics (Linux 7.2.6-arch2-1 x86_64), 12 logical CPUs, 15.0 GiB RAM.

The generator is open-loop. Request i is scheduled at i/offered_rate, every slot is issued, and p99 is completion time minus scheduled time. A closed loop is not used for these figures.

The server was pinned to CPUs 0-7 (8 logical CPUs). The generator was pinned to CPUs 8-11 (4) with 4 tokio worker threads. Generation, before that pin, used every logical CPU. Both share this machine.

The generator was not the limit on any scenario (median scheduled-to-send stayed within half of p99, or the server used at least 4 of its 8 cores).

Data: 2000000 live records, 2100000 stored entries, 4 base segments of up to 500000 entries, delta 100000, successor 50000 (packed before the mixed window, installed at its midpoint). Chunk size 262144 bytes, 1302 chunks in the installed manifest. Seed `0x5eed7a21`. Title length 69 bytes. Stored 162.5 B/entry and 170.7 B/live record, beside the short-title spike's 139 B/record. Unique tokens make this corpus larger per record than that spike.

The full index of 129,357,278 records was not tested.

This run used the default counting shape from `docs/load/thresholds.md`. The 20,000,000-record setting was not run.

Thresholds below are the bars frozen in `docs/load/thresholds.md` before the counting run. This command does not edit that file.

Peak RSS is the highest VmRSS sample of the server, taken every 200 ms during that scenario. The process stays up, so a later scenario starts from memory earlier ones already hold.

| scenario | offered | req/s | p50 ms | p99 ms | errors | server cores | peak RSS MiB | pass |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| item-hit-uniform | 50 | 50.1 | 2.14 | 3.94 | 0 | 0.10 | 190.9 | pass |
| item-hit-skewed | 100 | 100.1 | 0.84 | 2.62 | 0 | 0.07 | 206.4 | pass |
| item-miss | 20 | 20.1 | 0.38 | 0.70 | 0 | 0.01 | 206.4 | pass |
| infohash-hit-uniform | 30 | 30.1 | 3.96 | 5.69 | 0 | 0.11 | 225.4 | pass |
| infohash-hit-skewed | 50 | 50.1 | 0.85 | 4.94 | 0 | 0.05 | 227.1 | pass |
| infohash-miss | 20 | 20.1 | 3.42 | 3.88 | 0 | 0.06 | 226.7 | pass |
| chunk-whole | 40 | 40.1 | 1.15 | 1.53 | 0 | 0.03 | 279.2 | pass |
| chunk-range | 40 | 40.1 | 0.33 | 0.60 | 0 | 0.01 | 279.4 | pass |
| manifest | 5 | 5.1 | 0.39 | 0.55 | 0 | 0.00 | 265.3 | pass |
| torznab-common | 5 | 5.1 | 3.50 | 5.90 | 0 | 0.02 | 266.5 | pass |
| torznab-rare | 5 | 5.1 | 12.40 | 28.07 | 0 | 0.07 | 283.4 | pass |
| http-announce | 10 | 10.1 | 0.36 | 0.51 | 0 | 0.00 | 283.4 | pass |
| http-scrape | 10 | 10.1 | 0.39 | 0.72 | 0 | 0.00 | 283.4 | pass |
| udp-announce | 20 | 20.1 | 0.23 | 0.37 | 0 | 0.00 | 283.4 | pass |
| mixed | 40 | 40.1 | 1.74 | 27.10 | 0 | 0.12 | 338.5 | pass |

Generator CPU and scheduled-to-send p50:

- item-hit-uniform: generator 0.04 cores, queue p50 0.00 ms, generator-limited false
- item-hit-skewed: generator 0.07 cores, queue p50 0.00 ms, generator-limited false
- item-miss: generator 0.03 cores, queue p50 0.00 ms, generator-limited false
- infohash-hit-uniform: generator 0.03 cores, queue p50 0.00 ms, generator-limited false
- infohash-hit-skewed: generator 0.07 cores, queue p50 0.00 ms, generator-limited false
- infohash-miss: generator 0.02 cores, queue p50 0.00 ms, generator-limited false
- chunk-whole: generator 0.06 cores, queue p50 0.00 ms, generator-limited false
- chunk-range: generator 0.03 cores, queue p50 0.00 ms, generator-limited false
- manifest: generator 0.01 cores, queue p50 0.00 ms, generator-limited false
- torznab-common: generator 0.01 cores, queue p50 0.00 ms, generator-limited false
- torznab-rare: generator 0.00 cores, queue p50 0.00 ms, generator-limited false
- http-announce: generator 0.01 cores, queue p50 0.00 ms, generator-limited false
- http-scrape: generator 0.01 cores, queue p50 0.00 ms, generator-limited false
- udp-announce: generator 0.03 cores, queue p50 0.00 ms, generator-limited false
- mixed: generator 0.04 cores, queue p50 0.00 ms, generator-limited false

## Reload

The successor pack is written before the mixed window. At the midpoint the harness installs it and sends SIGHUP. `retry later` inside the reload window is reported and is not an error. The window is from SIGHUP until the new sequence is visible, and at least one second.

Adoption rebuilds the index and probes every segment; requests scheduled from SIGHUP until the new sequence is visible, or one second if that is later, stay under 500 ms with no errors.

Sequence 2 → 3. Adoption took 52 ms. During the window: n 40, errors 0, excused retry-later 0, p99 27.93 ms. Reload bar 500 ms: pass.

Whole mixed window p99 was 27.10 ms (bar 150 ms), which includes the reload.

## Abuse

Pass/fail. RSS is the server process before and after the case. Growth is the larger of the VmRSS rise and the VmHWM rise.

| case | rss before MiB | rss after MiB | growth MiB | bound MiB | pass |
| --- | ---: | ---: | ---: | ---: | --- |
| idle | 338.5 | 338.8 | 0.3 | 128 | pass |
| slow | 338.9 | 339.4 | 0.5 | 128 | pass |
| oversized | 339.4 | 339.9 | 0.4 | 64 | pass |
| flood | 339.6 | 340.7 | 1.1 | 128 | pass |
| udp-bad | 340.7 | 340.7 | 0.0 | 64 | pass |

udp-bad: admit: action 1 on try 3; item: status 200 body "{\"identifier\":\"r0000000000\",\"infohash\":\"00000000000000001731"; udp: action 1

No threshold was missed.
