---
synthesis:
  confidence: high
  verification: empirically-tested
  spike-artifact: docs/spikes/title-index-at-scale/finding.md
spike_id: indexer-7nd.1
run_at: 2026-12-06T14:55:35-06:00
version-pinned: tantivy@0.27.0
verdict: go
---

# Embedded title search at catalogue scale

Can `index-server` serve whole-catalogue BM25 title search with exact totals and mediatype counts using an embedded Tantivy index? Can it rebuild for a signed catalogue edition within plausible VM budgets and apply append-only segment refreshes incrementally?

The inspected server already intersects catalogue title postings. Both Torznab and JSON search use `scan_titles` to return matches in identifier order with a bounded window, and JSON labels totals as lower bounds when that window fills. This spike tests the cost of relevance ranking and exact full-result facets. Existing manifest adoption has been observed at 52–1,058 ms, so an edition rebuild needs a separate preparation step ahead of the snapshot swap. [Catalogue title lookup](../../../crates/index-format/src/index.rs#L249) · [Server search window](../../../crates/index-server/src/search.rs#L165) · [Reload measurements](../../LEARNINGS.md#L8)

## Method

The production catalogue supplied every record in the primary benchmark. Signed manifest sequence 2, SHA-256 `f04057672dd28fb2707f0cf3234c0771e00bb47fb843ac71195c17e0ac7381d3`, listed **90,884,774 entries**, **22 disjoint base segments**, and **60,697 × 256 KiB chunks** (15.91 GB). The spike verified the signature using the deployed publisher's public key and verified the chunk length, BEP 52 root and SHA-1 against the manifest. It used the workspace `index-format` crate and its record and directory decoders through a standalone crate. A reader sampled whole record blocks near evenly spaced ordinal midpoints in every segment, weighted by segment entry count. Six HTTPS connections with a generic User-Agent cached 6,233 directory and record chunks (1.63 GB), yielding **11,471,044 distinct visible records**. The exact-size runs systematically subsampled each decoded partition in proportion to its size. The production corpus required zero replicated records at 1M, 5M or 10M. Median title length was 34 characters and 6 tokens, with 99th percentiles of 163 characters and 25 tokens. [Production manifest](https://catalog.worldtree.network/manifest) · [Corpus statistics](corpus-summary.json)

The release benchmark ran on an AMD Ryzen 5 5500U with 6 physical cores, 12 hardware threads and 15.0 GiB of RAM visible to Linux, using an Intel SSDPEKNW010T8 NVMe SSD under dm-crypt and Btrfs. Rust was 1.95.0. The writer used 4 indexing threads and a 320 MB total writer heap budget, with automatic merges disabled. Build wall time starts at reading the extracted local corpus and includes the final commit. The signed-chunk fetch and extraction are separate preparatory steps. File timestamps put the cache transfer at about 93 seconds and the subsequent local verification, decoding and JSONL write at about 14 seconds for 11.47M records. Production rebuilds can read locally held packs, and a 129M extrapolation of that separate preparation pass is about 2.6 minutes. Index size is the sum of file lengths. Linux `VmHWM` and `VmRSS` report process memory, including resident file mappings. The kernel page cache as a whole is outside those measurements.

The schema used Tantivy's lowercase English stemmer and term frequencies and positions for titles. It indexed identifier components split on `_`, `-` and `.`, with a separate exact, stored identifier. It indexed mediatype and multi-valued collection facets and kept size and source segment sequence as fast `u64` fields. Each request parsed text terms as a conjunction, collected 25 BM25 hits and read their stored identifiers. A separate unscored facet pass counted every match. The sum is the exact total because every document has one mediatype, with missing values assigned to `unknown`. The harness checked the sum against Tantivy's independent `Count` collector for each query. Reported latency excludes HTTP, queue time and packing the remaining catalogue fields into the response. [Tantivy 0.27.0](https://docs.rs/crate/tantivy/0.27.0) · [Benchmark code](bench/src/main.rs)

Fresh reader processes opened each index on a warm host. Each then warmed the fixed 12-query mix and the common word, and measured 100 executions per query with one request in flight. The main table uses one search thread. Four-thread samples use parallel traversal within a single request. The fixed mix is `popeye`, `jazz`, `minecraft`, `new york`, `radio drama`, `civil war`, `world war two`, `alice in wonderland`, `star trek voyager`, `linux`, `public domain` and `music`. The stem of “the” appears in 12.45% of the 10M cohort.

## Measured results

| Real docs | Build wall | Index bytes | Peak build RSS | Reader open | Open / warm RSS | Mix p50 / p99 | “the” matches | “the” p50 / p99 |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 1M | 6.90 s | 110.3 MB | 413 MiB | 1.15 ms | 8.9 / 41.1 MiB | 0.136 / 0.245 ms | 124,628 | 1.69 / 1.81 ms |
| 5M | 25.84 s | 491.5 MB | 460 MiB | 2.60 ms | 13.3 / 103.5 MiB | 0.551 / 1.074 ms | 622,302 | 8.24 / 8.52 ms |
| 10M | 51.15 s | 910.3 MB | 489 MiB | 5.08 ms | 18.1 / 166.8 MiB | 1.096 / 2.259 ms | 1,244,708 | 18.29 / 23.85 ms |

At 10M, four search threads gave **0.550 / 0.889 ms** p50/p99 for the mix and **5.06 / 6.03 ms** for “the,” with 167.4 MiB warm reader RSS. At 10M the separate high-match stress index appended one sentinel word to every fourth title. That term matched exactly 2,500,000 documents. It took **30.72 / 31.67 ms** p50/p99 on one search thread.

## 129M extrapolation

The planning target remains 129M even though the inspected signed edition had 90.9M entries. Scaling from the 10M real run by 12.9 gives the following first-order estimates. The four-thread numbers use the separate four-thread 10M run.

| Metric | 129M linear estimate |
|---|---:|
| Title index | 11.74 GB |
| Rebuild wall | 11.0 min |
| Reader open | 65 ms with warm metadata |
| Reader RSS | 234 MiB at open / 2.10 GiB after the fixed queries |
| Mix p50 / p99 | 14 / 29 ms with one search thread, 7 / 11 ms with four |
| “the” match count | 16.06M |
| “the” p50 / p99 | 236 / 308 ms with one search thread, 65 / 78 ms with four |
| 25%-frequency stress term p50 / p99 | 396 / 409 ms for 32.25M matches with one search thread |

Index size grew sublinearly across the cohorts, from 110 to 91 bytes per document. Build time was approximately linear between 5M and 10M. Build RSS was already close to a plateau with the fixed writer heap, and opening costs follow physical segment count, mapped metadata and cache state. A mechanical 12.9× extrapolation of 10M peak build RSS would give 6.16 GiB and overstate the incremental memory cost of streaming with a bounded writer. The serve RSS extrapolation describes this query mix's touched pages and should vary with query diversity and cache pressure. Query latency follows matched postings and physical-segment fan-out more closely than catalogue size.

A separate 129M calibration indexed perturbed copies of the production sample. It streamed 12 passes over the 11.47M records, proportionally subsampled each pass to 10.75M, prefixed identifiers with the pass number, and added a pass-specific title token to every sixteenth document. It retained real titles, mediatypes, collections and item sizes. The append fixture also marked 20,000 evenly spaced documents. This reproduces document volume and match rates while reusing the sample’s vocabulary and title distribution.

| 129M calibration | Measured |
|---|---:|
| Index size | 11.62 GB |
| Build wall | 12.07 min |
| Peak build RSS | 514 MiB |
| Tantivy physical segments | 555 |
| Reader open | 0.66–1.52 s across the two serving runs |
| Reader RSS | 149–155 MiB at open / 1.71–1.74 GiB warm |
| Mix p50 / p99 | 16.91 / 28.96 ms with one thread, 6.90 / 10.36 ms with four |
| “the” matches | 16,055,928 |
| “the” p50 / p99 | 220.68 / 235.92 ms with one thread, 64.25 / 70.17 ms with four |

The replicated run broadly confirmed the disk, rebuild and warm-query estimates. Reader opening took an order of magnitude longer than the estimate from the small index. A separate first-query probe requested eviction of the benchmark index files from page cache. The reader took **7.70 s** to open and the first four-thread “the” query took **6.83 s**. The operating system treats eviction as advisory, so this is a single observed cold-start case.

**VM budget.** The measurements support a VM with **8 vCPUs, 16 GiB RAM and a 100 GB SSD** for background edition rebuilds and the measured query workload. At the earlier 18.0 GB catalogue estimate, the packs plus two 11.74 GB title-index generations use about **41.5 GB** of file space. The remainder gives room for pack replacement, filesystem headroom and the host. The rebuild slot should allow **about 15 minutes** for local extraction and construction on comparable hardware, with lookup and the previous search edition continuing while the new reader is opened and warmed. The warm figures assume that frequently accessed postings and facet columns remain resident. Full production latency will depend on hydration, cache residency and competing workloads. [Catalogue size estimate](../scale-129m/finding.md)

## Incremental by catalogue segment

**Works for append-only manifest transitions.** The benchmark used one Tantivy index, tagged each document with its source sequence and committed the 22 production base partitions separately. This created 88 Tantivy segments because of the four writer threads. At 10M this layout built in **52.0 s**, occupied **941.5 MB** and opened in **7.63 ms**. Before refresh, its mix p50/p99 was **1.47 / 2.72 ms** and “the” was **18.18 / 18.49 ms**.

The production edition has disjoint base ranges, so the spike manufactured one next segment from real rows. It issued exact-identifier deletes for 20,000 evenly spaced base records, reinserted 10,000 of them with changed titles and mediatype, and left 10,000 tombstoned. It added 40,000 new identifiers with titles and metadata copied from the test corpus. That is **50,000 live upserts plus 10,000 tombstones**, for 30,000 net new visible documents. All operations went into one commit. Tantivy wrote four new postings segments and native live-doc bitsets over the old 88 segments. The reader held at the old generation still saw all 20,000 old title sentinels. The new reader saw zero old markers and exactly 10,000 replacement markers all in `software`. Exact identifier lookups confirmed sampled replacements and tombstones. The test exercised visibility in the ranking, total and facet paths.

At 10M the append took **0.213 s** to stage, **1.066 s** through durable commit and **1.069 s** through reader reload. Index files grew **9.57 MB**. The refresh process reached **445 MiB** RSS with the fixture and validation readers open. To estimate query overhead, the harness cloned the final index's metadata with delete references cleared and hard-linked the same postings. The median “the” was **18.39–19.10 ms** masked versus **18.10–18.16 ms** in that deliberately stale control, about **1–6%** higher. Mix median differences stayed within **0.05 ms**. The control admitted **2,437** stale “the” matches and all 20,000 old sentinel matches. Common-word p99 ranged from **18.64–21.09 ms** masked and **18.44–18.48 ms** in the control across two runs per condition. A mechanical 12.9× wall-time extrapolation gives **13.8 s**. The same refresh on the 129M replicated index took **9.58 s** through adoption, grew the index by **24.14 MB**, and reached **3.37 GiB** RSS during validation, mostly mapped file pages. Staging took **0.230 s**, close to the 10M result. Delete application dominated the rest. With the same 50,000 upserts, postings growth stays roughly fixed and dense delete masks grow with the number of physical documents in affected segments.

For production, open an edition-scoped reader after committing all newly appended entries in manifest order. An upsert deletes the exact identifier before adding its replacement. A tombstone issues the same delete with no replacement. Hold the matched reader with the adopted catalogue `Arc<Snapshot>` so in-flight requests keep a consistent edition. Put the manifest ID in Tantivy’s prepared commit payload and verify the pairing before adoption and during crash recovery. A non-append manifest can take the offline rebuild path. For that path, a streaming merge of the catalogue’s identifier-sorted segments can select each newest entry and omit tombstones before feeding Tantivy. Memory in the merge is bounded by the number of open segment readers. Suffix compaction preserves catalogue visibility and can later be handled as an explicit reconciled transition. The spike used native bitsets for visibility and one searcher for shared BM25 statistics across all indexed segments. [Tantivy prepared commit](https://docs.rs/crate/tantivy/0.27.0/source/src/indexer/prepared_commit.rs)

## Trade-offs and risks

- Exact mediatype counting must visit every match. Common words scale roughly with postings traversed, and higher document frequency, reader cache misses, load and executor contention can move tail latency. Admission control on “exact all” requests matters when the same process also serves catalogue chunks and tracker traffic. The benchmark measured search in isolation with one request at a time.
- Tantivy's default BM25 statistics use physical document and token counts and term dictionary frequencies. Deletes mask hits and counts immediately, while deleted documents can still affect IDF and length statistics until segments merge or a rebuild compacts them. Merge scheduling and longer delta histories remain unmeasured. An append checks delete terms across physical segments, so cost also depends on the number of segments and identifiers touched.
- English stemming changes the current unstemmed token-matching semantics and drops overlong tokens. Titles span languages and catalogue categories. Ranking relevance, non-English analysis, identifier lookup, catalogue record hydration, and mixed HTTP workloads need separate verification. Runtime cold-cache performance depends on available page cache and the VM's storage.
- PostgreSQL `pg_trgm` can index substring and fuzzy lookups if those become product requirements. PostgreSQL full text can use a GIN-backed `tsvector` with stemming. Its built-in `ts_rank` and `ts_rank_cd` consult matching vectors, and exact grouping still processes the visible matches. A primary key and transactions make newest-wins maintenance straightforward. An edition-consistent sidecar also needs a database lifecycle, row/index storage, WAL and snapshot coordination. This spike measured Tantivy only. [PostgreSQL trigram indexes](https://www.postgresql.org/docs/18/pgtrgm.html) · [PostgreSQL ranking](https://www.postgresql.org/docs/18/textsearch-controls.html#TEXTSEARCH-RANKING) · [PostgreSQL full-text indexes](https://www.postgresql.org/docs/18/textsearch-indexes.html)

Run the reproduction script from any directory. Set `REPEAT_FULL=1` to include the 129M run. It caches the manifest and chunks under the ignored work directory. A newly fetched manifest may describe a later edition. [Reproduction commands](repro-command.sh) · [Raw measurements](results.jsonl)

go
