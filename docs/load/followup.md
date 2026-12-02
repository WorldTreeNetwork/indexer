# Load follow-on

The counting run in [report.md](report.md) and [result.json](result.json) is unchanged, including its `abuse-udp-bad` miss. The thresholds in [thresholds.md](thresholds.md) are unchanged. This note is the diagnosis, the two later default runs, and the capacity sweep.

## abuse-udp-bad was a harness defect

The counting-run case was `probe_item(ctx, 0) && probe_udp(ctx, 0)`, and the note only said "good request failed afterwards". Reproduced against the counting-run data directory (`target/index-load/data`, manifest sequence 3) with a fresh server process, so hash 0 was cold the same way it is after a reload:

1. 2000 HTTP announces of unknown infohashes, 32 at a time, finished in 1.52 s. 1904 replies were `retry later` and 96 were `unregistered torrent`. That empties the 32/s membership bucket.
2. 500 UDP announces with connection id `ff ff ff ff ff ff ff ff`, from `127.0.0.1:56583`. That socket is not the probe's socket. `bad_connection_ids` binds its own `127.0.0.1:0` and does not read the replies.
3. Item `r0000000000` returned HTTP 200.
4. A BEP 15 connect plus announce of hash 0, from `127.0.0.1:43934`, returned action 3, 19 bytes, body `retry later`.
5. The same announce one second later returned action 1, 20 bytes.

The false half was `probe_udp`. `probe_item` was true, so the `&&` did call the UDP probe. The server's reply was `retry later`, not `Connection ID missmatch`, and not a timeout.

The three candidates, against that reply:

- The probe did not pick up a late mismatch from the flood. The flood socket and the probe socket are different local ports, and the reply that arrived was `retry later`.
- The 500 replies were queued on the flood socket, not the probe. The probe got a 19-byte reply immediately. The 5 s timeout was not what failed.
- Record 0 is announceable. The same hash returned action 1 once the membership bucket refilled, and the item lookup was HTTP 200.

Hash 0 stays cold across the counting run's reload. The post-reload mixed announces are slots 290–299 and 390–399, which are hashes 2 through 15. Hash 0 was last admitted at sequence 2. After the reload its swarm sequence does not match, so the announce takes a membership token. The flood has just spent that bucket. An empty bucket returns `retry later` and does not change the table. `probe_udp` treated that as failure.

No bad-packet sequence found here makes a later good announce fail. After hash 0 was hot, 500 bad ids from one socket, 500 bad ids from 500 sockets, and 20,000 unread bad announces (probed every 200) all got action 1. The unread flood never pushed a good connect over 2 ms. That is not a tracker bug on this server.

The case now admits hash 0 first, allowing `retry later` for 2.5 s, then sends the bad ids from a separate socket, then requires an item 200 and a UDP action 1 on the next try. The note records the admit reply, the item status, and the UDP reply. Run 2 admitted on try 3 and the post-packet announce was action 1. Run 3 admitted on try 1 and the post-packet announce was action 1. RSS did not move.

## Three default runs

Same command shape as the counting run. Run 1 is the committed result (exit 2, only `abuse-udp-bad`). Runs 2 and 3 are `run-2/` and `run-3/`, both exit 0, on the index-server binary rebuilt for this follow-on. req/s agrees to 0.1. p99 spread is the difference between the highest and lowest of the three.

| scenario | run 1 req/s | run 2 | run 3 | spread | run 1 p99 ms | run 2 | run 3 | p99 spread |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| item-hit-uniform | 50.1 | 50.1 | 50.1 | 0.0 | 5.31 | 3.94 | 3.00 | 2.31 |
| item-hit-skewed | 100.1 | 100.1 | 100.1 | 0.0 | 4.96 | 2.62 | 2.28 | 2.68 |
| item-miss | 20.1 | 20.1 | 20.1 | 0.0 | 1.98 | 0.70 | 0.59 | 1.39 |
| infohash-hit-uniform | 30.1 | 30.1 | 30.1 | 0.0 | 21.51 | 5.69 | 5.78 | 15.82 |
| infohash-hit-skewed | 50.1 | 50.1 | 50.1 | 0.0 | 8.30 | 4.94 | 4.71 | 3.59 |
| infohash-miss | 20.1 | 20.1 | 20.1 | 0.0 | 14.64 | 3.88 | 4.16 | 10.76 |
| chunk-whole | 40.1 | 40.1 | 40.1 | 0.0 | 4.76 | 1.53 | 3.62 | 3.23 |
| chunk-range | 40.1 | 40.1 | 40.1 | 0.0 | 0.74 | 0.60 | 0.51 | 0.23 |
| manifest | 5.1 | 5.1 | 5.1 | 0.0 | 0.77 | 0.55 | 0.80 | 0.25 |
| torznab-common | 5.1 | 5.1 | 5.1 | 0.0 | 5.87 | 5.90 | 6.48 | 0.62 |
| torznab-rare | 5.1 | 5.1 | 5.1 | 0.0 | 27.13 | 28.07 | 27.31 | 0.94 |
| http-announce | 10.1 | 10.1 | 10.1 | 0.0 | 1.04 | 0.51 | 0.65 | 0.52 |
| http-scrape | 10.1 | 10.1 | 10.1 | 0.0 | 1.97 | 0.72 | 0.60 | 1.37 |
| udp-announce | 20.1 | 20.1 | 20.1 | 0.0 | 4.40 | 0.37 | 0.41 | 4.03 |
| mixed | 40.0 | 40.1 | 40.1 | 0.0 | 37.97 | 27.10 | 26.99 | 10.98 |

Every scenario bar passed on all three runs. Server cores on the busiest scenario, mixed, were 0.15, 0.12, and 0.12. The widest p99 gap is infohash-hit-uniform, 21.51 ms on run 1 against 5.69 and 5.78 on the two later runs. Runs 2 and 3 sit together. All three tails are under the frozen bars.

## Capacity sweep

No pass/fail. Output is [sweep/sweep.md](sweep/sweep.md) and [sweep/sweep.json](sweep/sweep.json). Default index, 4 s open-loop steps, rate doubled from the scenario's offered rate until p99 went over 1 s or errors went over 1% of issued requests. HTTP and UDP announce were warmed first. Mixed steps start after one reload (sequence 2 to 3, adopted in 1058 ms); that reload is not a threshold.

| scenario | last offered/s | achieved req/s | p99 ms | server cores | generator cores | what saturated |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| item-hit-uniform | 3200 | 3197 | 23 | 5.37 | 2.98 | CPU, FACT 15 lookup cache. Next, 6400/s, p99 1958 ms at 7.51 of 8 cores |
| infohash-hit-uniform | 960 | 960 | 20 | 4.02 | 1.08 | CPU, FACT 15. Next, 1920/s, p99 2617 ms at 7.88 cores; issuing stopped at the overrun deadline |
| chunk-whole | 10240 | 10238 | 3 | 1.61 | 3.80 | Generator's 4 cores. Next, 20480/s, p99 1508 ms, server 3.66 cores, generator 3.45, queue median 754 ms |
| torznab-rare | 80 | 80 | 75 | 1.74 | 0.08 | CPU walking the 128-chunk search budget. Next, 160/s, 164/640 replies were `body missing <token>` at 7.62 cores, p99 527 ms |
| http-announce | 5120 | 5120 | 2 | 0.14 | 3.95 | Announce token bucket, 8192/s. Next, 10240/s, 6144 `retry later`, p99 still 2 ms, server 0.22 cores |
| udp-announce | 5120 | 5120 | 3 | 0.10 | 3.95 | Same announce bucket. Next, 10240/s, 6425 `retry later`, p99 3 ms, server 0.15 cores |
| mixed | 640 | 638 | 130 | 4.68 | 0.71 | CPU. Next, 1280/s, 124/5120 errors were `body missing <token>`, retry-later 0, server 7.59 cores |

Chunk-whole is the step where the generator's 4 cores were the limit instead of the server. At 10240/s the generator used 3.80 cores and the server 1.61, with p99 at 3 ms. Doubling made the queue median 754 ms and p99 1508 ms while the server was still at 3.66 of 8. HTTP and UDP announce also pinned the generator near 3.95 cores, but those steps held, and the next step stopped on `retry later` from the 8192/s announce bucket with p99 still 2–3 ms. That is the bucket, not the generator.

Mixed did not stop on the 32/s membership cap. The early steps re-admitted the 32 hot hashes, so the 1280/s step had zero `retry later`. Its errors were Torznab replies missing the rare token, at 7.59 cores.

The server answered after the sweep: item HTTP 200, UDP action 1 on the first try. It did not go down.

The full index of 129,357,278 records was not tested. The 20,000,000-record setting was not run.
