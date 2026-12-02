# Design: add-ingest-crawler

## Context
`index-format` (fecf61f) builds sorted segments. `index-server` (21b5ef7)
publishes them through `store::Publisher` and serves whatever manifest is
installed. This crate is the only writer. Scale is 129,357,278 items, about
19.5 GB, about 13,000 pages of 10,000 (FACT 3, FACT 4). Nothing in the crawl
holds that set in RAM (FACT 8: one full segment peaks near 221 MiB; the sort
budget is separate and capped).

The scrape API was probed again (`docs/spikes/ia-scrape-resume/finding.md`):

- `count` below 100 is rejected. Documented maximum is 10000.
- `total` shrinks as the cursor advances (10580, then 10480, then 10380 on
  `collection:prelinger`). It is not a collection size. The crawler never
  reads it: not for progress, not for a completeness check, not to decide
  that the crawl is finished.
- The cursor decodes to `[{"identifierSorter":"<last identifier of this page>"}]`.
- Fetching stops when the response has no `cursor` value. That is the end
  signal in archive.org's about-search pseudo-code and in the
  `internetarchive` client's scrape loop. A 41-item page and a 0-item page
  both came back without a `cursor` key; non-final prelinger pages had one
  (`docs/spikes/ia-scrape-resume/finding.md`).
- `updatedate` is not returned. `oai_updatedate` is a list of ISO-8601
  timestamps. `publicdate` and `addeddate` are single timestamps.
  `item_size` is a number. `collection` is an array and includes `fav-*`.
- One response ignored a valid cursor and a different query and replayed
  page 1. A second fetch of one cursor a few seconds later matched. A long
  crawl's cursor stability is not established. Publish does not depend on it.

## Crate
`crates/index-crawler`, package `index-crawler`, lib `index_crawler`, binary
`index-crawler`. Depends on `index-server` (and so on `index-format`). No
edits under `crates/index-server` or `crates/index-format`.

Commands:

```
index-crawler full    --data DIR --state DIR (--signing-key FILE | INDEX_SIGNING_KEY_FILE)
index-crawler refresh --data DIR --state DIR (--signing-key FILE | INDEX_SIGNING_KEY_FILE)
index-crawler rollup  --data DIR --state DIR (--signing-key FILE | INDEX_SIGNING_KEY_FILE)
```

Shared flags: `--query` (default `*:*`), `--scrape-url` (default
`https://archive.org/services/search/v1/scrape`), `--page-size` (default
10000), `--min-interval-ms` (default 2000), `--user-agent` (default
`index-crawler/0.1`), `--sort-budget` (default 256 MiB), `--chunk-size`
(default 262144), `--max-entries` (default 4194304), `--rollup-after`
(default 8; 0 disables the automatic rollup), `--overlap-secs` (default
172800), `--min-percent` (default 90), `--allow-shrink`, `--replace`.

The library entry points take a `SigningKey` and the same options, so tests
do not shell out. The binary is a thin clap wrapper.

## Signing key
`--signing-key` is a path to a file of exactly 32 raw bytes
(`SigningKey::from_bytes`). If the flag is absent, the path is
`INDEX_SIGNING_KEY_FILE`. The flag wins when both are set. The process never
writes those bytes, never logs them, and never copies the file into the data
directory or the state directory. Logs name the path only. A wrong length is
an error before any crawl. Tests use `index_server::testing::test_key`.

The public key is stored in the state catalog (it is already inside every
signed manifest). A catalog whose public key differs from the key in hand
refuses to publish.

## Two directories
`--data` is the server data directory. The only files this crate adds there
are the ones `Publisher` writes (`manifest.ixsm`, `segments/s{seq:020}.seg`,
the lock, and pack tmps). `--state` is everything else. The state path must
not be the data path and must not sit inside it.

```
<state>/
  catalog.json     query, chunk size, max entries, public key,
                   watermark_unix, base_segments
  crawl.json       in-progress fetch checkpoint
  pages/NNNNNNNN.page
  runs/plan.json
  runs/NNNN.run
  emit.json        in-progress pack emit
  rollup.tmp       compact output, only while rollup runs
```

`catalog.json` survives a successful run. `crawl.json`, `pages/`, `runs/`,
and `emit.json` are the resume log. A new `full` or `refresh` after
`published: true` deletes that resume log and starts clean. A run that has
not published resumes. A different `--query` than the catalog refuses,
unless `full --replace` (which also replaces the catalog's query).

## Fetch
Pages come from a trait:

```rust
trait ScrapeTransport: Send {
    fn get(&mut self, url: &str, user_agent: &str) -> Result<ScrapeResponse>;
}
```

`ScrapeResponse` is status, headers, and body. The production transport is
reqwest. Tests point it at `http://127.0.0.1:<port>/` and never at
archive.org. The URL is built with the query, the field list
`identifier,btih,title,item_size,mediatype,collection,oai_updatedate,publicdate,addeddate`,
`count`, and `cursor` when resuming.

Politeness, all in the client, including tests when they opt in:

- Wait `--min-interval-ms` between request starts. Default two seconds.
- Send `Cache-Control: no-cache` and `Pragma: no-cache`.
- User-Agent is the flag, default `index-crawler/0.1` (no name, email, or URL).
- 429 and 5xx, and a connection failure: sleep `Retry-After` when it is a
  delay in seconds, otherwise 1s doubled each time, capped at 300s. Eight
  tries, then return the error. The checkpoint does not move.
- Any other 4xx fails immediately.

A body is a page only when it parses as `{items, count, total, cursor?}`.
`count` must equal `items.len()`.

`total` is not parsed for any decision. The crawl does not print a
percentage and does not compare counts to it.

End of results. A response with no `cursor` field, or with `cursor` null,
is the last page. Its items, if any, are subject to the order rules below
and then the fetch stops. An empty item list and no cursor is an empty
result, which is finished, not an error. A cursor that is present means
another page exists even when `count` is below the page size. This was
confirmed against the about-search documentation, the `internetarchive`
client, a 41-item page with no cursor key, a 0-item page with no cursor
key, and non-final pages that did carry a cursor (finding above).

Order rules, checked before a page is spooled. Identifiers on the page
that are non-empty are strictly ascending in byte order. If a previous
page was accepted, this page's first identifier is strictly greater than
that page's last identifier. When the page has a cursor, its
`identifierSorter` equals this page's last identifier. A missing
identifier is a skipped bad item, not an ordering failure. A page that
fails is not written. The same request is retried with the 429/5xx
backoff, up to eight attempts. After that the process exits non-zero
with an error that names the rule that failed. The checkpoint stays on
the last accepted page, so a later run resumes there instead of
publishing a short index.

Each accepted page is written to `pages/.NNNNNNNN.page.tmp`, fsynced, and
renamed to `pages/NNNNNNNN.page`. Then `crawl.json` is fsynced with
`next_page`, the next cursor, and the skip counts. A tmp, or a page file
past the checkpoint, is deleted on resume and that index is fetched again.

## Normalize
Each item becomes at most one live record.

- No identifier, or empty: skip, count `skipped_bad`.
- No `btih`, or not 40 hex bytes: skip, count `skipped_no_btih`. The record
  format requires an infohash (FACT 7).
- `item_size` missing or not a non-negative integer that fits in `u64`: skip,
  `skipped_bad`.
- `title` and `mediatype` missing become empty strings. A non-string is
  `skipped_bad`.
- `collection` may be a string or an array. Drop entries whose name starts
  with `fav-`. Sort the rest by bytes and dedupe.
- `updated_unix` is the maximum of the parsed `oai_updatedate` values, then
  `publicdate`, then `addeddate`. Missing or unparsable timestamps
  contribute nothing. An item with none uses 0. This number is not stored
  in the index record. It is only the refresh watermark.

A repeated identifier does not get a newest-wins merge. The order rules
already reject a page that repeats or rewinds an identifier, so a spooled
crawl is strictly ascending and has one row per identifier. The merge
checks that again and stops if it is broken.

A record must fit in `chunk_size - 5` bytes (the block header). Encoding
matches `index_format`: one kind byte, length-prefixed UTF-8 strings
(shortest LEB128), 20 raw infohash bytes, LEB128 size, LEB128 collection
count. While the encoding is over the limit, drop one character from the
end of the title on a char boundary. If it still does not fit, drop
collections from the end. If it still does not fit, skip and count
`skipped_oversize`. The identifier is never truncated.

## Sort
Accepted pages are the source of truth. Sort runs are reproducible from
them: page files in index order, records packed until `--sort-budget`
bytes, written in spooled order and rejected if a run repeats or
rewinds an identifier, then
written with tmp and rename. `runs/plan.json` records the budget, the page
count, and the run list. On resume a matching plan is kept; anything else
is deleted and the sort starts over. A killed sort loses at most the
uncommitted run. Sort reads only page files below the checkpoint, so a
page renamed after a crash but not yet recorded is deleted and fetched
again rather than merged.

The merge is a heap over the runs. It checks strict identifier ascent and
stops if a record repeats or rewinds. The merge streams. It does not write
a second full copy of the index.

Memory during sort is the budget plus one run of output, not the corpus.
Memory during emit is the merge heap plus one `SegmentBuilder` (under the
512 MiB build budget at the default cap). A default segment is about 2,200
chunks of 256 KiB (scale-129m measured 2,224). That is under mesh-core's
per-segment chunk cap of about 130,000 (DECISION 6). The crawler does not
raise `max_entries` past a size that would cross that cap at the configured
chunk size: `max_entries` stays the format default unless the operator
lowers it.

## Publish
`SegmentBuilder` does not sort (FACT 7). The merge feeds it in ascending
identifier order. `build_segments` writes every segment into one sink, and
a pack is one segment, so emit does what `index_server::testing::write_segments`
does: one `Publisher::pack_writer(seq)`, one `SegmentBuilder`, `finish`,
`commit`, then the next seq. Seqs start at one past the high water. The
high water is the max of every seq in the installed manifest, every
`segments/s*.seg` already on disk, and `emit.json`. Abandoned packs are
never reused, because a published pack cannot be replaced (DECISION 2).

The lock: `Publisher::open` is called when emit starts, not during fetch or
sort. It is dropped after `install` returns (or on failure). A full ~19 GB
emit holds the lock for that disk write. The server does not take this lock,
so it keeps serving. Another publisher waits. Fetch and sort of a multi-hour
crawl do not hold it.

`emit.json` is fsynced after each successful `commit`, with the seq, the
number of records consumed, and the chunk refs. Resume skips that many
merged records and continues at the next seq. A pack tmp
(`segments/.s{seq}.seg.tmp`) for the seq about to be written is removed
when the published pack is absent: it is the crashed writer's uncommitted
output, which `PackWriter` would otherwise refuse to replace. A published
pack is never deleted. `.publish.lock` is never deleted.

If the published pack for the current seq already exists (crash after
`commit` and before the checkpoint), the same records are rebuilt into a
sink that keeps only chunk refs. The pack's length and per-chunk roots must
match. A match advances the checkpoint. A mismatch stops. The pack is not
overwritten.

Manifest. No installed manifest: `Manifest::genesis` with `sequence` set
to 1 and the new segments, then `sign` and `install`. This matches the
server fixture's first manifest. An installed manifest:
`Manifest::successor` (sequence + 1, parent id, same chunk size and
publisher). `created_unix` is wall time at the start of the publish
generation, stored in `crawl.json`, so a resume signs the same body.

`full` installs a successor whose segment list is only the new segments
(a rewrite). Previous segments stay on disk and drop out of the manifest,
which is how removals become invisible. That also means a crawl that
stopped early, or a cached page that looked like the end, would drop most
records for every reader. Before any pack is written, `full` counts the
merged records and refuses to publish when an installed manifest has a
record count above zero and the new count is below `--min-percent`
(default 90) of that count. `--allow-shrink` is the explicit override.
The refusal installs nothing, leaves the previous packs alone, and leaves
the fetched pages in the state directory so the operator can rerun with
the flag or keep crawling. The first publish into an empty data directory
has nothing to compare and is not refused. The percentage is record
counts, never `total`.

Old packs stay. `full` does not delete packs the new manifest no longer
lists, and the server never garbage-collects them (FACT 12). A full crawl
of the archive is about 19.5 GB. Each later `full` leaves another copy of
that on disk, because the new segments use fresh sequences and the old
files cannot be replaced. Deleting them is not part of this change: a
running server may still have the old packs mapped. The growth is called
out for a follow-up; this crate does not unlink packs.

`refresh` installs a successor
whose segment list is the installed segments plus the new delta segments
(an append). Zero kept records on a refresh installs nothing and leaves
the manifest alone. Zero kept records on a full against an installed
non-empty index fails the shrink guard unless `--allow-shrink`. A first
publish of an empty result has nothing to compare and installs an empty
sequence-1 manifest. `install` already refuses a manifest that is not
newer or whose packs are missing or the wrong length.

Chunk size and max entries on a refresh or rollup must equal the installed
manifest and the catalog. A difference refuses before any fetch.

## Refresh, removals, rollup
`refresh` requires a catalog from a published `full`. It finds new and
changed items without `updatedate`, which this scrape does not return.
The field is `oai_updatedate`. Internet Archive documents it as the union
of addeddate, indexdate, publicdate, reviewdate, and updatedate, and a
scrape item returns it as a JSON array of ISO-8601 timestamps. The query
is the catalog query plus ` AND oai_updatedate:[YYYY-MM-DD TO *]`. The
day is the UTC date of `watermark_unix - overlap`, default overlap 48
hours, so items that landed during the previous crawl are seen again.
The bound is a calendar day, so the window over-fetches by up to a day
on top of the overlap. Re-upserting a record is safe: the newest segment
wins, and the bytes of an unchanged record are the same.

What this misses. An item whose only change is outside every
`oai_updatedate` component is not returned. A deletion is not returned
either, and absence looks the same as "not modified". One probe of an
`oai_updatedate` range came back as the unfiltered first page and was
confounded by the cache, so it is not proven that the live endpoint
applies the clause (`docs/spikes/ia-scrape-resume/finding.md`). If it
ignores the clause, pages still arrive in identifier order and are
spooled. The crawler does not compare `total` to detect that, because
`total` is not a size. The result is a large upsert delta, not a deleted
index. The operator's recourse is `full`.

A watermark of 0 means the full crawl kept no parseable timestamp.
`refresh` refuses in that case rather than scraping from 1970-01-01.

Deletions at the Internet Archive are only reflected by the next `full`.
`refresh` writes upserts only. It does not write tombstones and does not
claim to detect removals.

The removal path is `full`. The new manifest lists only the freshly built
base, so an identifier that was not in this crawl is not in the index.
That rewrites chunk ids for the whole base. Replicas refetch. It is never
started automatically. DECISION 1's consequence is accepted: space and
old chunk ids are reclaimed only by this rewrite, not by a mid-list
compaction. There is no mid-list compaction here.

Watermark advances to the max `updated_unix` among records kept by the
publish that just succeeded, and never moves backward. `updated_unix` is
the maximum parsed `oai_updatedate`, else `publicdate`, else `addeddate`.

`base_segments` in the catalog is the segment count after `full`, and is
unchanged by refresh and by rollup. Delta count is
`manifest.segments.len() - base_segments`.

`rollup` runs when the operator asks, and after a successful refresh when
the delta count is at least `--rollup-after` (default 8). Zero disables
the automatic call. Rollup compacts the suffix
`base_segments..segment_count` with `index_format::compact`. Tombstones
would be kept, because the range does not start at the oldest segment;
refresh does not produce any. The result replaces that suffix. Seqs are
fresh, above the high water. `compact` writes every output segment into
one sink, so the sink is a file in the state directory and the bytes are
then split into one pack per returned descriptor. The publisher lock is
held from the compact read through `install`, so the manifest cannot
change under the read. No deltas means rollup exits zero and installs
nothing. `base_segments == 0` refuses rather than full-compacting.

A full rebuild from IA is only the `full` command. Rollup does not
re-scrape and does not drop base segments.

## Resume equals a clean run
Against a source that returns the same bytes for the same page request,
a crawl killed at any of these points yields the same pack bytes as a
crawl that was not killed: mid-response, after a page rename and before
the checkpoint, mid-sort, mid-segment, after `commit` and before
`emit.json`. That is the acceptance. The manifest body is the same too
when `created_unix` was checkpointed, which it is.

It is not a promise that one pass over archive.org observed every item.
A page that rewinds or repeats identifiers is not spooled, and after the
bounded retries the crawl stops with the checkpoint on the last accepted
page. A `full` that would shrink the installed record count below
`--min-percent` does not publish unless `--allow-shrink` is set. The
operator can resume after the source is fixed, pass `--allow-shrink` when
the smaller base is intentional, or delete the state directory and start
over.

## Tests
No test connects to archive.org. A local HTTP server speaks the scrape
shape, accepts a small `count`, and can close the connection or exit after
N pages. Assertions:

- Kill mid-crawl, run again, pack bytes match a clean run of the same fixture.
- Adding an item and running `refresh` makes it visible and leaves prior
  segment packs byte-identical.
- Missing `btih`, `fav-*`, and title truncation.
- A fake server that replays page 1: the replay is not spooled, the crawl
  errors after the retries, page 0 stays checkpointed, and no manifest is
  installed.
- `full` refuses a base of 8 records over an installed 10 unless
  `--allow-shrink`, and publishes a base of 9 over 10.
- A body whose `total` is always 1, or always huge, is still fetched until
  `cursor` is absent.
- `Publisher::try_open` succeeds while a fetch is blocked, and fails while
  emit holds the lock.
- 429 then success: the test clock records the `Retry-After` sleep.

## Risks
- A cached page that still advances identifiers and is internally sorted
  can be spooled. The order checks cannot invent items that were never
  returned, and `total` is not used to detect the swap. The shrink guard
  is what stops a short cached `full` from replacing a larger index.
- `oai_updatedate` as a query was not shown to filter (one probe,
  confounded by the repeated page). IA documents it as the field for
  "what changed". If the live endpoint ignores it, refresh appends an
  in-order upsert of whatever came back. It does not delete the installed
  index.
- Day resolution on the watermark over-fetches by up to a day on top of the
  48 hour overlap. Those are upserts.
- Holding the lock for a 19 GB emit blocks other publishers for that write.
  It does not block readers.
- Each `full` leaves the previous generation's packs on disk, about 19.5 GB
  each. This crate does not delete them.
