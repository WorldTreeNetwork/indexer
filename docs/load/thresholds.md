# Load thresholds

These bars were written before the counting run. They say what a small public mirror needs, not what this machine might be able to do. Do not edit the numbers, the sentences, or the mix after seeing results. A miss is a finding.

The harness is open-loop. Request `i` is scheduled at `t = i / offered_rate`. Every slot is issued, including ones that are already late. p99 is the nearest-rank completion time minus the scheduled time (`ceil(n * 99 / 100) - 1` on the sorted samples). That includes queueing. A closed loop that waited for each response before sending the next would hide latency under overload, and it is not used for these figures.

Achieved req/s is successes divided by the time from the first scheduled slot to the last completion. A server that meets the latency bar still finishes slightly after the last slot, so the req/s bar is 95 percent of the offered rate, rounded down. An error is a transport failure, a timeout (5 s), or a status other than the one that scenario expects. The error bar is zero.

## Command

```
cargo build -p index-server -p index-load --release
./target/release/index-load --server ./target/release/index-server --out-dir docs/load
```

A second run of that command on the same machine uses the same seed, sizes, rates, ports, and CPU pin. Defaults: records 2000000, segment-entries 500000, delta-records 100000, successor-records 50000, stride 20, window-secs 12, seed 0x5eed7a21. HTTP `127.0.0.1:18080`, UDP `127.0.0.1:18081`. The server is `index-server serve` with `--reload-secs 0` (SIGHUP only), the default lookup cache (256 chunks), and the default tracker membership cap (32 cold announces per second). Nothing listens outside loopback.

Generation uses every logical CPU. During the measurement the server is pinned to CPUs 0-7 (8) and the generator to CPUs 8-11 (4), with 4 tokio worker threads. Both share this machine's memory and caches.

The generator was the limit on a scenario when the median time from scheduled to send is more than half of p99 and the server used under 4 of its 8 cores. That is reported. It is not a pass.

## Data

The default index is a few million records, several base segments (500000 entries each), one installed delta, and a successor delta. Chunk size is 256 KiB. Records are synthetic, written only through `index_server::store::Publisher`. Identifiers are `r` plus 10 digits. Every title is about 70 characters, carries the token `mirror`, and carries a unique token `t` plus those digits. The delta rewrites every 20th identifier and adds the token `delta1`. The successor rewrites the odd stride and adds `delta2`.

Uniform lookups are a fixed splitmix of the slot and the seed over the whole catalog, not a sequential scan, so they do not sit inside one cached chunk. Skewed lookups take the first 1024 records 90 percent of the time and a uniform record otherwise. Misses use the prefix `m` or an infohash whose first 8 bytes are `u64::MAX`, neither of which is stored.

FACT 8 measured 139 B/record stored on a short-title spike. This corpus has longer titles and a unique token on every record, so its stored bytes per entry will be higher. The report prints the measured figure beside 139. The full index of 129,357,278 records (about 19.5 GB) was not tested.

Larger setting, not part of the counting run, and still not the full index:

```
./target/release/index-load --server ./target/release/index-server \
  --records 20000000 --segment-entries 2000000 \
  --delta-records 500000 --successor-records 100000 \
  --out-dir /tmp/index-load-large
```

## Scenarios

Announce and scrape cycle 32 known infohashes. Those hashes are warmed, one at a time, before `http-announce`, `udp-announce`, and `mixed`, and that warmup is outside the measured window. UDP announce does a BEP 15 connect and then the announce, on every request. A rare Torznab search counts as success only when the body contains the requested token. A common search counts when the body contains `mirror`.

`retry later` is the tracker's specified answer when an announce races a new manifest sequence (DECISION 7). Inside the reload window only, those replies are counted in their own column and are not errors. Anywhere else, `retry later` is an error. Any other failure is always an error. p99 still includes every issued request.

The successor segment is packed before the mixed window, so the generator's build CPU is not inside that window. At the midpoint the harness installs the manifest and sends SIGHUP.

| scenario | offered req/s | pass req/s | pass p99 ms | why |
| --- | ---: | ---: | ---: | --- |
| item-hit-uniform | 50 | 47 | 100 | A small public mirror should still answer identifier lookups when clients are spread over the whole catalog and the chunk cache cannot help; 50 per second is a busy mirror, and 100 ms is still an interactive page. |
| item-hit-skewed | 100 | 95 | 20 | Repeat lookups of a handful of popular items are the common case and should hit a warm cache; 100 per second with a 20 ms tail is that crowd. |
| item-miss | 20 | 19 | 50 | Unknown identifiers are a trickle of 404s from bad links and probes; 20 per second at 50 ms is enough for a small mirror. |
| infohash-hit-uniform | 30 | 28 | 100 | Magnet clients resolve infohashes scattered across the catalog; 30 per second at 100 ms covers a small mirror. |
| infohash-hit-skewed | 50 | 47 | 30 | A few active swarms are resolved over and over; 50 per second at 30 ms is that hot set. |
| infohash-miss | 20 | 19 | 50 | Hashes this index does not carry should 404 quickly; 20 per second at 50 ms matches the identifier-miss budget. |
| chunk-whole | 40 | 38 | 50 | Forty full 256 KiB chunks per second is about 10 MB/s, a modest piece rate for a small mirror, with a 50 ms tail. |
| chunk-range | 40 | 38 | 30 | Ranged reads of 4 KiB are the cheap path of those same clients; 40 per second should stay under 30 ms. |
| manifest | 5 | 4 | 30 | Clients refresh the manifest occasionally; 5 per second at 30 ms is plenty for a small mirror. |
| torznab-common | 5 | 4 | 250 | A common title word is what a Torznab app sends while someone searches; 5 per second with a quarter-second tail is a small mirror's search box. |
| torznab-rare | 5 | 4 | 250 | A rare token is one title, and a small mirror still has to answer it; the same 5 per second and quarter-second tail is the budget. |
| http-announce | 10 | 9 | 50 | After a swarm is known, HTTP announces are tiny; 10 per second at 50 ms covers the peers of a small mirror, on the hot path rather than the 32-per-second membership cap. |
| http-scrape | 10 | 9 | 50 | Scrapes are read-only table reads; 10 per second at 50 ms is the same small peer population asking for counts. |
| udp-announce | 20 | 19 | 30 | A UDP announce including a fresh BEP 15 connect is the usual tracker client; 20 per second at 30 ms is a small mirror's UDP load on the hot set. |
| mixed | 40 | 38 | 150 | A small mirror's real hour is this mix rather than one endpoint; 40 requests per second with a 150 ms tail is the bar for the whole window, reload included. |

Mixed proportions, in order, over each 100 requests: item-hit-uniform 40, item-hit-skewed 15, infohash-hit-uniform 10, chunk-range 10, torznab-rare 10, manifest 5, http-announce 5, udp-announce 5.

Adoption rebuilds the index and probes every segment; requests scheduled from SIGHUP until the new sequence is visible, or one second if that is later, stay under 500 ms with no errors.

## Abuse

Pass/fail only, not a throughput score. The server's RSS stays inside the bound and a good request still succeeds afterwards. RSS is the server process, sampled before the case and after it.

- abuse-idle connections 200 hold 8 rss-mib 128. Two hundred connections that send nothing, held 8 seconds.
- abuse-slow connections 40 hold 8 rss-mib 128. Forty connections that drip a request one byte at a time and never finish it, held 8 seconds.
- abuse-oversized header-kib 256 rss-mib 64. One request with a 256 KiB header. The server refuses or drops it.
- abuse-flood announces 2000 rss-mib 128. Two thousand HTTP announces for infohashes that are not in the index. `unregistered torrent` and `retry later` are expected and are not the pass condition.
- abuse-udp-bad packets 500 rss-mib 64. Five hundred UDP announce packets with a connection id the server did not mint.

The following good request is an identifier hit (HTTP 200). After the bad UDP packets it is also one real connect plus announce of a known hash (action 1).
