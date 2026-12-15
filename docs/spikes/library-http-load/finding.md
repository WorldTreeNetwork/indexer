# Local synthetic HTTP load

Release decision remains NO-GO: this experiment cannot establish representative host capacity.

Reproduce from repository root:

```sh
cargo test -p index-server --test library_release_load -- --ignored --nocapture
python3 docs/spikes/library-http-load/summarize.py
```

The ignored integration test builds 10,000 distinct signed identifiers and infohashes, varied title lengths/term frequencies, two media types and matching enrichment with SnapshotWriter. It enables the real title reader, waits for publication, builds the library reader and serves actual localhost HTTP. Eight closed-loop clients run for at least 60 seconds: four title and four library with language/year facets and filters. Admission is configured to two concurrent requests and zero queued. A full metadata generation refresh runs after 25 seconds under traffic. Compact raw request tuples contain mode, latency microseconds, HTTP status and truncation. Summary includes all responses (including busy); it must not be read as successful-query latency alone.

`run.log`, `requests.json`, `summary.json`, `resources.json` and `host.json` retain evidence. First responses are after index builds and cache warming; they are not true cold-cache observations. No cache drops were performed. Resource samples are observed /proc values, not enforced memory limits. CPU affinity is inherited, not pinned. Disk peak was not successfully measured. Concurrent browser integration and unrelated host activity may interfere; loadavg is retained but interference is not isolated.

Limitations: enrichment is deliberately simple and mostly uniform (Alice/English/1979/prose); corpus is synthetic and not representative. Description indexing is disabled. Title and library share process, runtime and machine; traffic is separate clients rather than separate machines. No gateway. No assertions for filtered paging, identity across refresh, rollback, low chunk budget, memory/disk caps or crash recovery are present in this harness. Those acceptance items remain outstanding; existing regression tests do not substitute for this experiment. A successful refresh measures one refresh, not starvation or repeated-rollup lag bounds. No release or production-fit claim is justified.

The initial execution completed traffic but failed writing results because the output path was relative to Cargo's crate cwd. The harness now anchors output to CARGO_MANIFEST_DIR. `/usr/bin/time` is unavailable; /proc samples replace it.

Measured corrected run: elapsed_s=60.763141958 requests=285199. Refresh: 4427 ms. Observed sampled process VmHWM maximum: 149476 KiB (includes server and clients).

title: 182623 responses, 3043.72/s over nominal 60s; p50/p95/p99 [1.154, 1.819, 4.592] ms; status {'200': 182623}; truncation {'busy': 180994, 'None': 1629}; first response 2.755 ms.

library: 102576 responses, 1709.60/s over nominal 60s; p50/p95/p99 [1.245, 1.929, 55.77] ms; status {'200': 102576}; truncation {'None': 1033, 'busy': 101543}; first response 73.109 ms.

Most responses were admission busy despite HTTP 200: successful search throughput is far below response throughput. This run demonstrates saturation/rejection behavior, not acceptable user service.

## Paced follow-up (separate evidence)

The second trial uses `paced_http_load` and writes `paced-v1.json`, preserving the original overload tuples. Build with `cargo test -p index-server --test library_release_load --no-run`, then run `python3 docs/spikes/library-http-load/run-paced.py` from repository root. The wrapper executes the compiled test on the first two CPUs in its allowed affinity and sets process-local RLIMIT_AS to 8 GiB; this bounds address space, not RSS. No system limits change. The fixture is bounded at 10,000 rows and library generation `max_bytes=100000000`. Default admission is retained. Four clients each offer at most 4 requests/s (16 total); missed intervals skip rather than burst. Actual completed rates use measured elapsed time and include the final requests draining.

Records have unique signed IDs/infohashes, 97 title topics, varying term repetitions, 31 creator groups, 75 years, four languages and varying prose. Prose indexing is enabled. Each path alternates broad `owl dusk` and selective `topic7`; library requests use English and inclusive 1960–2000 filters plus language/year facets. Title receives the same parameters but follows its existing title semantics. A successful useful response must be HTTP 200, parse as JSON with numeric total and record array, have no truncation, and contain useful results. Every outcome is retained, including empty, malformed, transport-error and truncated responses; these cannot enter successful-only metrics.

Before traffic, filtered offset 0 and 10 return ten records each with disjoint identifiers. During traffic the source changes creator revision, publishes its head by rename, rebuilds, and rejects the old identity with generation truncation and no records. The retained original head is atomically restored during traffic; tick reuses its retained reader and the original page identity returns. Afterwards a fresh AppState with empty process-local hydration cache and one-chunk budget must return budget truncation, total zero and no records. This is a deterministic budget mechanism check, not physical I/O fault injection.

A sampler starts before fixture build and collects owned temporary-directory logical file sizes and process /proc status/stat every 200 ms through refresh, rollback and budget verification. Sampled maximum can miss shorter peaks; logical bytes exclude filesystem allocation overhead. Resource figures cover clients and server in one process. They do not include compiler/other host processes. No crash or power-loss experiment. First measured requests follow index construction and paging probes; neither trial measures true OS-cold cache.

Historical overload untruncated HTTP-200 candidates, using actual 60.763141958 seconds: title 1629 (26.809/s), p50/95/99 12.192/24.109/39.265 ms; library 1033 (17.000/s), 102.113/152.319/197.171 ms. **These cannot be called verified successes**: the old tuple schema did not preserve body validity and mapped parse failure to null. There is no sound way to recover strict successful-only historical metrics. The paced trial fixes that evidence gap with explicit validity/usefulness fields and assertions.

Initial paced setup rejected a nonconforming snapshot filename before traffic. Renaming the file to the validated sweep naming convention fixed the harness. No product change was required.

### Measured paced result

Passed: 1,044/1,044 valid useful HTTP-200 responses, zero transport/body errors or truncations. Actual traffic duration 65.110637598 s; achieved 16.034 requests/s total. Normal admission on two CPUs was 2 concurrent / 8 queued.

| Path/query | Useful requests/s | p50 / p95 / p99 ms |
|---|---:|---:|
| title/owl dusk | 4.024 | 22.009 / 106.22 / 157.836 |
| title/topic7 | 3.993 | 13.558 / 42.411 / 75.732 |
| library/owl dusk | 4.024 | 67.668 / 131.307 / 187.975 |
| library/topic7 | 3.993 | 26.487 / 57.716 / 80.702 |

Refresh 4388 ms; retained-head rollback 482 ms. Sampled peak owned logical disk 17,331,407 bytes; sampled process VmHWM 70,384 KiB. Sample-window process CPU consumption 53.16 seconds (includes build, server and clients). CPU affinity 0,1 was confirmed in sampled Cpus_allowed_list; RLIMIT_AS was enforced at 8 GiB. This is a virtual-memory bound, not a physical-memory guarantee.

Paging disjointness, refresh old-identity truncation, retained identity restoration and low-budget empty response assertions all passed. Successful-only metrics include the refresh and rollback periods. First-response values are retained in paced-summary.json; they follow warm-up probes. Host load averages are retained in every resource sample; the separate browser worker and other host processes were not isolated, so interference remains possible.

Scoped rustfmt check and clippy (`cargo clippy -p index-server --test library_release_load --no-deps -- -D warnings`) passed. The intermediate all-useful assertion failure produced no retained request evidence; the final run retains every outcome and happens to have all responses useful. Local acceptance is complete; release remains NO-GO for representative capacity and broader integration gates.
