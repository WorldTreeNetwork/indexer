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
