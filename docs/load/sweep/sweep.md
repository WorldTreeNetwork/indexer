# Capacity sweep

No pass/fail. This section does not use the thresholds in `thresholds.md` and it does not change the counting run in `result.json`.

Default index shape, 2000000 records. Each step is an open loop for 4 s, starting at that scenario's offered rate and doubling. A step holds while p99 is at most 1 s and errors are at most 1% of issued requests. The row is the last rate that held. Issuing stops 2 s after the window so a collapsed step does not wait out a 5 s timeout on every remaining slot.

HTTP and UDP announce are warmed onto the hot path first. Mixed is measured after one reload, so its announces start cold.

Before the mixed steps, a 2 s mixed window at 40/s installed the successor and sent SIGHUP. Sequence 2 -> 3 (adopted 1058 ms). Later mixed steps do not reload, so announces stay cold until the 32/s membership bucket admits them.

## Last rate that held

| scenario | offered/s | achieved req/s | p99 ms | errors | server cores | generator cores | what saturated |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| item-hit-uniform | 3200 | 3197.4 | 23 | 0/12800 | 5.37 | 2.98 | CPU, server 7.51 of 8 cores (FACT 15: uniform keys miss the 256-chunk lookup cache, and each miss re-hashes a 256 KiB chunk). Last held 3200/s at p99 23 ms, server 5.37 cores, generator 2.98 cores. Next 6400/s had p99 1958 ms, errors 0/25600, retry-later 0, server 7.51 cores, generator 0.31 cores |
| infohash-hit-uniform | 960 | 959.8 | 20 | 0/3840 | 4.02 | 1.08 | CPU, server 7.88 of 8 cores (FACT 15: uniform keys miss the 256-chunk lookup cache, and each miss re-hashes a 256 KiB chunk). Last held 960/s at p99 20 ms, server 4.02 cores, generator 1.08 cores. Next 1920/s had p99 2617 ms, errors 0/6558, retry-later 0, server 7.88 cores, generator 0.11 cores, issuing stopped at the overrun deadline |
| chunk-whole | 10240 | 10237.9 | 3 | 0/40960 | 1.61 | 3.80 | the generator's 4 pinned cores were the limit (generator 3.80 cores, server 3.66). Last held 10240/s at p99 3 ms, server 1.61 cores, generator 3.80 cores. Next 20480/s had p99 1508 ms, errors 0/81920, retry-later 0, server 3.66 cores, generator 3.45 cores |
| torznab-rare | 80 | 79.8 | 75 | 0/320 | 1.74 | 0.08 | CPU, server 7.62 of 8 cores (a rare-term search walks up to the 128-chunk budget). Last held 80/s at p99 75 ms, server 1.74 cores, generator 0.08 cores. Next 160/s had p99 527 ms, errors 164/640, retry-later 0, server 7.62 cores, generator 0.16 cores |
| http-announce | 5120 | 5120.1 | 2 | 0/20480 | 0.14 | 3.95 | announce token bucket (8192/s). Last held 5120/s at p99 2 ms, server 0.14 cores, generator 3.95 cores. Next 10240/s had p99 2 ms, errors 6144/40960, retry-later 6144, server 0.22 cores, generator 3.93 cores |
| udp-announce | 5120 | 5120.2 | 3 | 0/20480 | 0.10 | 3.95 | announce token bucket (8192/s). Last held 5120/s at p99 3 ms, server 0.10 cores, generator 3.95 cores. Next 10240/s had p99 3 ms, errors 6425/40960, retry-later 6425, server 0.15 cores, generator 3.93 cores |
| mixed | 640 | 638.3 | 130 | 0/2560 | 4.68 | 0.71 | CPU, server 7.59 of 8 cores. Last held 640/s at p99 130 ms, server 4.68 cores, generator 0.71 cores. Next 1280/s had p99 468 ms, errors 124/5120, retry-later 0, server 7.59 cores, generator 1.34 cores |

The chunk-whole sentence above was corrected after the run. The binary wrote the generic fallback because the queue median, 754 ms, was 234 µs under half of the 1508 ms p99. On the held step the generator used 3.80 of its 4 cores and the server used 1.61 of 8. The step rows were not changed.

## Steps

### item-hit-uniform

| offered/s | achieved req/s | p99 ms | errors | retry later | server cores | generator cores | held |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 50 | 50.2 | 6 | 0/200 | 0 | 0.10 | 0.04 | yes |
| 100 | 100.2 | 3 | 0/400 | 0 | 0.15 | 0.15 | yes |
| 200 | 200.2 | 3 | 0/800 | 0 | 0.37 | 0.27 | yes |
| 400 | 400.1 | 3 | 0/1600 | 0 | 0.53 | 0.55 | yes |
| 800 | 800.0 | 3 | 0/3200 | 0 | 1.07 | 0.91 | yes |
| 1600 | 1599.3 | 5 | 0/6400 | 0 | 2.21 | 1.74 | yes |
| 3200 | 3197.4 | 23 | 0/12800 | 0 | 5.37 | 2.98 | yes |
| 6400 | 4284.6 | 1958 | 0/25600 | 0 | 7.51 | 0.31 | no |

### infohash-hit-uniform

| offered/s | achieved req/s | p99 ms | errors | retry later | server cores | generator cores | held |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 30 | 30.2 | 12 | 0/120 | 0 | 0.12 | 0.04 | yes |
| 60 | 60.2 | 6 | 0/240 | 0 | 0.21 | 0.07 | yes |
| 120 | 120.1 | 6 | 0/480 | 0 | 0.43 | 0.12 | yes |
| 240 | 240.1 | 6 | 0/960 | 0 | 0.80 | 0.25 | yes |
| 480 | 479.9 | 6 | 0/1920 | 0 | 1.53 | 0.51 | yes |
| 960 | 959.8 | 20 | 0/3840 | 0 | 4.02 | 1.08 | yes |
| 1920 | 1085.2 | 2617 | 0/6558 | 0 | 7.88 | 0.11 | no |

- stopped issuing after the overrun deadline

### chunk-whole

| offered/s | achieved req/s | p99 ms | errors | retry later | server cores | generator cores | held |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 40 | 40.2 | 5 | 0/160 | 0 | 0.03 | 0.04 | yes |
| 80 | 80.2 | 1 | 0/320 | 0 | 0.04 | 0.11 | yes |
| 160 | 160.2 | 1 | 0/640 | 0 | 0.08 | 0.17 | yes |
| 320 | 320.1 | 1 | 0/1280 | 0 | 0.10 | 0.36 | yes |
| 640 | 640.2 | 2 | 0/2560 | 0 | 0.14 | 0.84 | yes |
| 1280 | 1280.2 | 1 | 0/5120 | 0 | 0.16 | 1.69 | yes |
| 2560 | 2560.1 | 1 | 0/10240 | 0 | 0.25 | 3.64 | yes |
| 5120 | 5120.0 | 2 | 0/20480 | 0 | 0.46 | 3.90 | yes |
| 10240 | 10237.9 | 3 | 0/40960 | 0 | 1.61 | 3.80 | yes |
| 20480 | 14834.9 | 1508 | 0/81920 | 0 | 3.66 | 3.45 | no |

### torznab-rare

| offered/s | achieved req/s | p99 ms | errors | retry later | server cores | generator cores | held |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 5 | 5.2 | 26 | 0/20 | 0 | 0.08 | 0.01 | yes |
| 10 | 10.2 | 27 | 0/40 | 0 | 0.13 | 0.01 | yes |
| 20 | 20.2 | 28 | 0/80 | 0 | 0.28 | 0.03 | yes |
| 40 | 40.0 | 27 | 0/160 | 0 | 0.59 | 0.07 | yes |
| 80 | 79.8 | 75 | 0/320 | 0 | 1.74 | 0.08 | yes |
| 160 | 108.5 | 527 | 164/640 | 0 | 7.62 | 0.16 | no |

- body missing t0001683841

- body missing t0000750962

- body missing t0000944846

- body missing t0001939697

- body missing t0000796678

### http-announce

| offered/s | achieved req/s | p99 ms | errors | retry later | server cores | generator cores | held |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 10 | 10.3 | 0 | 0/40 | 0 | 0.00 | 0.02 | yes |
| 20 | 20.3 | 1 | 0/80 | 0 | 0.00 | 0.01 | yes |
| 40 | 40.2 | 1 | 0/160 | 0 | 0.01 | 0.07 | yes |
| 80 | 80.2 | 1 | 0/320 | 0 | 0.01 | 0.06 | yes |
| 160 | 160.2 | 0 | 0/640 | 0 | 0.02 | 0.15 | yes |
| 320 | 320.2 | 0 | 0/1280 | 0 | 0.03 | 0.33 | yes |
| 640 | 640.2 | 2 | 0/2560 | 0 | 0.06 | 0.73 | yes |
| 1280 | 1280.2 | 0 | 0/5120 | 0 | 0.10 | 1.49 | yes |
| 2560 | 2560.2 | 1 | 0/10240 | 0 | 0.10 | 3.34 | yes |
| 5120 | 5120.1 | 2 | 0/20480 | 0 | 0.14 | 3.95 | yes |
| 10240 | 8704.0 | 2 | 6144/40960 | 6144 | 0.22 | 3.93 | no |

- announce retry later

### udp-announce

| offered/s | achieved req/s | p99 ms | errors | retry later | server cores | generator cores | held |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 20 | 20.3 | 3 | 0/80 | 0 | 0.00 | 0.02 | yes |
| 40 | 40.2 | 2 | 0/160 | 0 | 0.00 | 0.03 | yes |
| 80 | 80.2 | 0 | 0/320 | 0 | 0.01 | 0.10 | yes |
| 160 | 160.2 | 0 | 0/640 | 0 | 0.01 | 0.17 | yes |
| 320 | 320.2 | 0 | 0/1280 | 0 | 0.02 | 0.35 | yes |
| 640 | 640.2 | 2 | 0/2560 | 0 | 0.03 | 0.71 | yes |
| 1280 | 1280.2 | 2 | 0/5120 | 0 | 0.05 | 1.55 | yes |
| 2560 | 2560.2 | 5 | 0/10240 | 0 | 0.07 | 3.31 | yes |
| 5120 | 5120.2 | 3 | 0/20480 | 0 | 0.10 | 3.95 | yes |
| 10240 | 8633.8 | 3 | 6425/40960 | 6425 | 0.15 | 3.93 | no |

- action 3: retry later

### mixed

| offered/s | achieved req/s | p99 ms | errors | retry later | server cores | generator cores | held |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 40 | 40.2 | 24 | 0/160 | 0 | 0.10 | 0.04 | yes |
| 80 | 80.2 | 34 | 0/320 | 0 | 0.24 | 0.08 | yes |
| 160 | 160.2 | 101 | 0/640 | 0 | 1.04 | 0.16 | yes |
| 320 | 316.0 | 113 | 0/1280 | 0 | 2.05 | 0.34 | yes |
| 640 | 638.3 | 130 | 0/2560 | 0 | 4.68 | 0.71 | yes |
| 1280 | 1161.4 | 468 | 124/5120 | 0 | 7.59 | 1.34 | no |

- body missing t0000694547

- body missing t0000930882

- body missing t0000645898

- body missing t0001430752

- body missing t0000046751

## Afterwards

Server still answering: yes.

item: status 200 body "{\"identifier\":\"r0000000000\",\"infohash\":\"00000000000000001731"; udp: action 1 on try 1

The server answered an item lookup and a UDP announce after the sweep.

The full index of 129,357,278 records was not tested.
