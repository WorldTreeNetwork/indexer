# Design: add-library-facets

Initial protocol architecture draft by Fable 5.2 (protocol blast, medium) for
`indexer-2h4.9`. Reconciled by Codex driver against orchestrator Decisions 11/12 (steer.md), retaining Fable attribution. Final author vendor OpenAI. Proposal banner controls activation; fresh protocol advise is dispatched by the orchestrator. No nested delegation.

## Inputs and scope

Read against: root `indexer-2h4` (STEER, Decisions 1 to 10, FACTs 1 to 14),
node `.9` and its STEER, node `.10`, `add-library-search` at 187c94d/0d9cc6e
(`handoff.md`, `example-response.json`, `steer.md`, the `serve-http` delta),
ADR-005/006/007, `docs/spikes/library-feed`, `docs/spikes/library-capacity`,
and the code as it stands in `crates/library-format/src/lib.rs` and
`crates/index-server/src/library/{mod,ranking,schema,store,worker,http}.rs`.

In scope:

- `library.facets`: exact, bounded per-value counts for language and year.
- The language alias table, its normalization version and the rebuild.
- Resource bounds for the extra work, and how they show on the wire.
- The offline oracle that checks totals, `counts` and facets.
- The handoff to `.10`.

Out of scope: any frontend, a mediatype facet, creator/subject/collection
facets (high cardinality, no evidence), an "unknown" filter value, filtered
browse without a query, ranking policy changes, signed-format changes,
deployment, production measurement (`.11`).

## Facts from the code that bound the design

1. `library/ranking.rs` is pinned by SHA-256 in
   `add-library-ranking/policy-freeze.json`. `term_group`, `bonuses`, `all`
   and `any` are private; `QueryReader::rank` is the only entry and returns
   identifiers, tier totals and mediatype counts. It cannot return a
   language or year distribution, and this change SHALL NOT edit the file.
2. `rank` runs up to six searches today: `Count`, `MediaCounts` and
   `TopById` over the strict query, and the same three over the weak query
   when the filtered strict count is below `SPARSE_BELOW` (10) and there is
   more than one term. Only `TopById` scores.
3. Blending is decided per filter state from the filtered strict count. A
   different filter state can therefore have a different tier make-up.
4. The schema already has what facets need: `language` is `STRING | FAST`
   and written once per code, `year` is `u64 INDEXED | FAST` and written
   only when known. No schema or `library/1` format change is needed.
5. `Row::languages()` maps only `eng|english|en` and `ara|arabic|ar`
   (FACT 9). Codes are derived at index build from stored raw values
   (ADR-005), so new aliases need a rebuild, not a new sweep.
6. `Payload.normalization` is persisted. `store::open` and
   `source_compatible` refuse any other value, and `worker::tick` deletes a
   generation directory that fails to open.
7. `Settings` equality gates generation reuse (`store::open`,
   `worker::tick`). A query-time limit placed in `Settings` would force a
   rebuild whenever it changed.
8. tantivy 0.27.0: `Collector::collect_segment` is a provided method that
   may be overridden and `Weight::scorer` is public, so a collector can stop
   a pass early by returning an error. `StrColumn::term_ords(doc)` reads a
   multi-valued string column. Checked in the vendored source, not yet in a
   test (see Unverified hypotheses).
9. The upstream library changes (`add-library-metadata`, `-index`,
   `-ranking`, `-search`) are ACTIVE BUILD and not folded. Their
   requirements are not living yet.

## Decision 1: what a facet count is

A facet for dimension D describes the answer to a real neighbouring request:
the same query with every supplied filter **except D**.

Write F for the supplied filters (type, year, languages), `F∖D` for F with
D cleared, and `Answer(F)` for what the frozen policy selects:

    Answer(F) = Strong(F) ∪ Weak(F)   when |Strong(F)| < 10 and terms > 1
    Answer(F) = Strong(F)             otherwise

Then:

- `facets.language` is the distribution of normalized language codes over
  `Answer(F∖language)`.
- `facets.year` is the distribution of normalized years over
  `Answer(F∖year)`.

Each facet states the tier totals of its own base set, so a client can see
whether weaker matches were counted.

This keeps orchestrator Decision 7 intact. `total`, `strong_total`,
`weak_total` and `counts` stay fully filtered and unchanged. A facet count is
a fully filtered count of another real request. It is never a count taken
from a blend state that no request would produce.

Properties that follow, all exact and all checked by the oracle:

- P1. If D is not filtered, the D facet describes the list the reader is
  looking at: its base totals equal `strong_total` and `weak_total`.
- P2. Year: bucket counts sum to base total minus `unknown`.
- P3. Language: a record with several codes counts once per code, so the
  counts sum to at least base total minus `unknown`.
- P4. Click-through, base not blended (`weak_total` 0): the count for value
  v equals `strong_total` of the request with D set to v alone.
- P5. Click-through, base blended: the count for v equals `total` of the
  request with D set to v alone. (The strict count for v cannot exceed the
  base strict count, so the destination is blended too.)

### What a count is not

A count is not a destination total. Two cases differ, and both come from
sparse blending:

- Base not blended, value v has fewer than ten strict matches. Selecting v
  flips blending on, and the destination adds weaker matches the count did
  not include. The count is then the exact number of strong matches and a
  lower bound on the destination total.
- Language is multi-select with OR. Adding v to an existing selection gives
  a union, which no per-value count predicts.

One visible consequence: with `language=fr` selected and three strict
matches, the answer may be 3 strong plus 12 weak, while the language facet
(base: no language filter, 50 strict, not blended) says `fr: 3`. That is
consistent with `.8`, which labels each row's tier: three strong matches,
then weaker ones.

Alternatives weighed and not recommended (see Decisions needed, D1):

- Strong tier only, always. Stable, but in a sparse answer the values that
  occur only in weak rows are never listed.
- Exact destination totals for single-value selection. Needs the weak
  candidate set on every request, including broad ones where `rank` never
  runs it. That is the most expensive pass in the system, and it still
  cannot cover multi-select.

## Decision 2: language values are exact and bounded by the alias table

`facets.language.values` lists every canonical code with a non-zero count in
the base set, ordered by count descending, then code ascending. There is no
"top N" cut: the canonical code set is closed (Decision 6), so the list is
bounded by the table size (183 two-letter codes in the pinned source) and stays exact.

`unknown` is the number of base records with no normalized code. Those
records fail any supplied language filter (fixed by `.7`), so `.10` can tell
the reader how much a language filter hides. In the measured feed 43 to 80
percent of rows have no language at all.

When the dimension object is present, a code that is not listed has count
zero in the base set. This is the one place where absence means zero.

## Decision 3: year buckets are fixed decades

`facets.year.buckets` lists every decade with a non-zero count, ascending.
A bucket is `{min, max, count}` with inclusive years. Buckets are aligned to
multiples of ten: 1 to 9, 10 to 19, ..., 1970 to 1979, ..., 9990 to 9999.
There are at most 1000 buckets, so the list is exact without an overflow
rule. Buckets carry their own bounds; a client SHALL NOT assume the width.

`min` and `max` are the smallest and largest known year in the base set, or
null when none is known. `unknown` counts base records with no normalized
year.

Per-year counts inside a narrow selected range are useful but are not needed
for the launch journey. Not built here.

## Decision 4: opt in with `facets`, leave `.7` answers byte-identical

New parameter on `GET /v1/search?mode=library`:

- `facets`: one to eight comma-separated items counted before deduplication;
  each trimmed and ASCII-lowercased; each must be `language` or `year`;
  deduplicated in input order. A successful facet object contains limit and only requested dimension keys; unrequested dimension keys are omitted. An empty value, an empty item or an unknown
  name is JSON 400 with `no-store`.
- Validated with the other library parameters in `Parameters::parse`, so a
  bad value is 400 on exact and hall requests too. This matches Decision 9
  of `.7`.
- `facets` is not a metadata filter. It does not trigger the "filters need a
  query" 400. Title and default mode ignore it like any unknown parameter.

`library.facets` in the answer:

| Case | `library.facets` |
| --- | --- |
| `facets` not sent | key absent; the answer is byte-identical to `.7` |
| ranked success or `truncated: "depth"` | object |
| `truncated: "generation"` | `null` |
| exact, hall, empty, busy, budget | `library:null`, unchanged from .7; no facet object |

Facets do not depend on `offset` or `limit`. A client asks for them on the
first page and omits the parameter on later pages. They belong to the
answer's generation; `page_identity` covers them.

An old server ignores `facets` and returns no key. A client SHALL treat a
missing key as "no facet counts", never as zero.

## Decision 5: resource bounds

Facet work runs inside the same blocking closure and under the same
admission permit as `rank` and hydration. It adds no concurrency.

### Passes

A facet pass is one non-scoring search of a strict or weak base query with
one collector that reads the `language` and/or `year` fast columns.

| Supplied filters | Extra passes (strict + weak if base is blended) |
| --- | --- |
| neither year nor language | 1 + 1, shared by both dimensions |
| one of them | 2 + 2 |
| both | 2 + 2 |

At most four passes, none scoring, against up to six in `rank` today. When
D is not filtered its base is the current answer, so the two dimensions
share a pass whenever their bases coincide. Sharing is an optimisation only;
the contract below does not depend on it.

Order inside the closure: `rank`, hydration, then facets. A `budget` answer
discards everything, so facets are skipped once the chunk budget is spent.
Facets read no catalogue chunks.

### The facet limit

New option `--library-facet-max-docs N`, held on `library::Config`, **not**
in `Settings` (fact 7). Changing it needs a restart and no rebuild.

Rule, a pure function of set sizes:

> Dimension D is computed if and only if every tier in its base set has at
> most N documents: `|Strong(F∖D)| ≤ N`, and `|Weak(F∖D)| ≤ N` when the base
> is blended. Otherwise `facets.<D>` is `null`.

`null` means "too broad to count under this server's limit". It is not zero
and not an error. `facets.limit` echoes N.

Enforcement:

- When D is not filtered, the sizes are already in the `rank` page. A
  dimension over the limit costs no pass.
- When D is filtered, the base is wider than the current answer and its size
  is unknown. The collector counts matches in a shared atomic and stops the
  pass with a sentinel error once the count passes N. Overshoot is at most
  one collect block per search thread. The sentinel maps to `null`; any
  other error is a 500 like other index errors.

So each request collects at most about `4 × N` documents for facets.

The limit bounds matched documents, not postings traversed. A conjunction
with few matches can still walk long postings lists. That cost is the same
as the `Count` pass of the neighbouring request, which any client may
already send. No facet pass is more expensive than a request the server
already admits.

### Memory and wire

| Item | Bound |
| --- | --- |
| collector state per segment | 1000 decade counters, one counter per language term in the segment dictionary (at most the table size), four scalars |
| `values` | at most the canonical code count (183 in pinned source) |
| `buckets` | at most 1000 |
| facet JSON | roughly 6 KiB for languages and 40 KiB for years at the theoretical maximum; a few hundred bytes typically |

### Default

N has no measured basis yet. Proposed provisional default 1,000,000, with a
local measurement in this change and host calibration in `.11` (see
Decisions needed, D2, and Unverified hypotheses, H2). The value 0 is valid
and computes only empty bases.

Consequence for readers: a one-word broad query at production scale may
return `null` facets. The filters themselves still work. `.10` must render
that state (handoff below).

## Decision 6: language alias table, normalization version 2

### Evidence

`docs/spikes/library-feed/*-short.json`: 400 rows, 151 with a language, 26
distinct raw values, no multi-valued arrays, no delimiters. Forms seen:

- three-letter codes in the bibliographic form (`cze`, `ger`, `chi`, `gre`,
  `slo`) and the terminologic form (`fra`, `fas`);
- English names (`Arabic`, `English`, `Zulu`, `Tswana`, `Danish`);
- one withdrawn MARC code (`scc`, Serbian);
- two non-languages (`mul`, `english-handwritten`).

Today 82 of the 151 map (`eng`, `English`, `ara`, `Arabic`). The table below
maps 149; `mul` and `english-handwritten` stay unknown on purpose. The
sample is an identifier-prefix convenience sample (FACT 3). It supports the
rule, not a population coverage claim.

### Rule

Canonical code: ISO 639-1 two-letter code. `en` and `ar` keep their meaning,
so existing filter URLs keep working.

A raw value is trimmed and ASCII-lowercased, then looked up exactly. For
each language that has a two-letter code, the aliases are:

- the two-letter code;
- its ISO 639-2 bibliographic and terminologic three-letter codes;
- each `;`-separated variant of its ISO 639-2 English name, lowercased, and
  the same variant with one trailing parenthetical removed;
- extras observed in the measured feed and not covered above: `scc` → `sr`.

Anything else is unknown: no prefix match, no delimiter splitting, no name
shortening at a comma. An alias that would map to two codes is dropped from
the table, and a test fails if one appears. `mul`, `und`, `zxx`, `mis` and
languages with no two-letter code stay unknown. Raw values stay in the row
and in stored evidence as before; nothing raw goes on the wire.

Source of the table: pinned iso-codes JSON, byte-identical to installed version 4.20.1-1, with 183 alpha-2 entries and bibliographic/terminologic aliases. The immutable mirror URL, original bytes, SHA-256, upstream data-specific LGPL-2.1-or-later annotation and license are in preparation-evidence.md and evidence/language-provenance.json. During act preserve the original attribution, license and source alongside derived data under crates/library-format; do not relabel the data MIT. Parse once at first use. No new crate dependency, no network at run time. The crate
stays network-free.

`Row::year()` does not change.

### No alias resolution at query time

`.7` fixed that a `language` value is compared exactly and never treated as
an alias. This change keeps that. The canonical codes are discoverable from
the facet, and the website only sends codes it was given. `language=eng`
stays a well-formed code that matches nothing. (Decisions needed, D3.)

### Version and rebuild

- `library_format::NORMALIZATION_VERSION` becomes 2.
- A generation with `normalization: 1` is not opened, not published and is
  removed by the worker scan, as any incompatible generation is today. The
  next tick rebuilds from the same source snapshot. No new sweep.
- The new generation has a new random `build_id`, hence a new
  `page_identity`. A client paging across the upgrade gets
  `truncated: "generation"`. No page can mix alias versions.
- `Counts` gains `language_present` (bound rows whose language field is
  present) and `language_unmapped` (present, but no code derived), beside
  the existing `language_known`. The payload also keeps the 32 most frequent
  unmapped raw values, each clipped to 64 bytes, tracked over at most 4096
  distinct values with an `untracked` counter for the rest. This is how
  alias coverage is measured on a real feed. It stays in the internal payload only. Logs contain aggregate counts, never raw or clipped value labels; HTTP contains neither labels nor diagnostics.

Release consequence (for `.11`, not solved here): upgrading the binary
withdraws library mode until one full build finishes. Readers get the 503
with title retry in the meantime. Rolling the binary back deletes the
version 2 generation the same way.

## Decision 7: where the facet code lives, and how drift is caught

New module `library/facets.rs`. `ranking.rs` is not touched.

The module needs the same match sets as `rank` without its private helpers.
It rebuilds the selection only: the per-term group over the same field and
term pairs (including the typed-year clause for a four-digit term), the
strict conjunction, the weak `ceil(n/2)` rule minus the strict set, and the
filter from `library::filter` with one dimension left out. Bonus clauses are
`Should` clauses beside a `Must`; they change scores, not membership, so
they are omitted. `SPARSE_BELOW` and `MAX_TERMS` are read from
`ranking.rs`, not copied.

That is a second copy of the selection rule. Three guards:

1. Run time: when D is not filtered, the facet pass counts every document
   it sees. The counts must equal `strong_total` and `weak_total` from
   `rank`. A mismatch is a 500 ("library facet parity"), never a served
   count.
2. Offline parity: for every fixture query and filter state, the facet
   module's strict and weak counts equal `rank(..., limit 0)` totals.
3. Offline oracle (below), which shares code with neither.

The freeze test keeps asserting the `ranking.rs` hash.

## Wire example

`GET /v1/search?mode=library&q=owl+dusk&type=audio&year=1970-1989&language=en&facets=language,year`

Keys outside `library` and the `context` array are as in `.7` and are
elided. Numbers are illustrative and internally consistent.

```json
{
  "total": 7,
  "counts": { "audio": 7 },
  "library": {
    "policy": "library-ranking/1",
    "generation": "d7d0d52a707977b1e9cb87e80974a203",
    "page_identity": "library-ranking/1:d7d0d52a707977b1e9cb87e80974a203",
    "source_generation": 1,
    "strong_total": 3,
    "weak_total": 4,
    "filters": {
      "type": "audio",
      "year": { "min": 1970, "max": 1989 },
      "languages": ["en"]
    },
    "context": [],
    "facets": {
      "limit": 1000000,
      "language": {
        "scope": {
          "type": "audio",
          "year": { "min": 1970, "max": 1989 },
          "languages": []
        },
        "strong_total": 12,
        "weak_total": 0,
        "unknown": 5,
        "values": [
          { "code": "en", "count": 3 },
          { "code": "fr", "count": 3 },
          { "code": "de", "count": 2 }
        ]
      },
      "year": {
        "scope": { "type": "audio", "year": null, "languages": ["en"] },
        "strong_total": 5,
        "weak_total": 9,
        "unknown": 2,
        "min": 1964,
        "max": 1996,
        "buckets": [
          { "min": 1960, "max": 1969, "count": 2 },
          { "min": 1970, "max": 1979, "count": 4 },
          { "min": 1980, "max": 1989, "count": 3 },
          { "min": 1990, "max": 1999, "count": 3 }
        ]
      }
    }
  }
}
```

Reading it:

- The answer itself is blended: 3 strong, 4 weak, all English, 1970 to 1989.
- Language base (no language filter): 12 strict matches, so not blended.
  `en: 3` equals the answer's `strong_total` (P4). Seven records have a
  code; one carries both `en` and `fr`, so the counts sum to 8 (P3).
- Year base (no year filter): 5 strict, so blended with 9 weak, 14 in all.
  Twelve have a year (P2). The two selected decades hold 4 + 3 = 7, the
  answer's `total` (P5).

`scope` is the `.7` filter echo with the facet's own dimension cleared.

Too broad, and generation mismatch:

```json
{ "facets": { "limit": 1000000, "language": null, "year": null } }
{ "facets": null }
```

## Offline oracle tests

New file `crates/index-server/tests/library_facets.rs`. No network, no
production data.

### Oracle

The oracle decides membership without the query engine, the facet module or
`rank`:

- Tier per document: `QueryReader::matched_fields` gives the fields each
  analyzed term hit, by direct postings lookup. A term group is satisfied
  when any field matched, or the term is four digits equal to the document's
  expected year. All groups satisfied is strict; at least `ceil(n/2)` but
  not all is a weak candidate.
- Filters per document: mediatype from the signed record; year and language
  codes from **hand-pinned expected values in the test corpus**, not from
  `Row::year()` or `Row::languages()`. An unbound or mismatched row is
  unknown for both.
- From those: `Strong(F)`, `Weak(F)`, the blend rule, `total`, tier totals,
  `counts`, and every facet field for both base sets.

The test compares the oracle to the HTTP JSON for the full matrix below.

### Corpus

Generated in the test from a fixed seed, a few thousand records:

- raw language forms for the same code (`fre`, `fra`, `French`, `fr`),
  records with two or three codes, unmapped values (`mul`,
  `english-handwritten`, a delimited `eng; fre`), absent language;
- years at decade edges (1979, 1980), at 1 and 9999, invalid dates,
  conflicting dates, absent date;
- absent, orphan and wrong-infohash metadata rows;
- more than one index segment, so collector merging is exercised;
- query terms planted so that strict counts land at 0, 9, 10 and well above
  10, with and without weak candidates.

### Matrix and named cases

Every query × {no filter, year, language, both} × {no type, one type}, with
single and multiple languages and open and closed year ranges. Named cases
that must be present:

- strong answer and weak (blended) answer, each with year alone, language
  alone and both together (the `.9` acceptance line);
- current answer blended while a facet base is not (the `fr: 3` case);
- strict count 9 versus 10 on both the answer and a base;
- a one-term query (never blended);
- an answer with total 0 whose facets are non-empty;
- a selected code that matches nothing;
- P1 to P5 asserted directly through HTTP, including click-through for
  every listed value and bucket;
- `truncated: "depth"` returns the same facets as offset 0;
- facets are identical across pages and absent when not requested, and the
  not-requested answer equals the `.7` answer byte for byte.

### Limits and failure paths

- Limit N at base size minus one, equal and plus one, for a filtered and an
  unfiltered dimension, strict and weak tier: `null` exactly when the rule
  says so. N = 0.
- The early-stop pass returns `null`, not 500, with several search threads.
- A forced parity mismatch (test hook) returns 500.
- `facets` validation: empty, empty item, unknown name, nine items,
  duplicates, upper case; on ranked, exact and hall requests; all `no-store`.
- Generation mismatch returns `facets: null` and takes no permit.
- Busy and budget answers carry no `library` object.
- Default and title mode and Torznab are unchanged with `facets` present.

### Alias table and rebuild

In `crates/library-format`:

- every distinct raw language value in `docs/spikes/library-feed/*-short.json`
  is classified against a pinned expectation table (24 mapped, 2 unknown);
- table invariants: no alias maps to two codes, every canonical code is two
  ASCII letters, `en` and `ar` keep their version 1 aliases, table size and
  the checked-in source digest are pinned;
- negative cases stay unknown: `mul`, `und`, `english-handwritten`,
  `eng; fre`, a non-ASCII upper-case name.

In `crates/index-server/tests/library_index.rs`:

- a verified generation whose payload says normalization 1 is refused at
  open and after restart, the next tick rebuilds from the same source
  snapshot, and the new generation has a different identity;
- filter parity after the rebuild: for every canonical code in the corpus,
  the `language=<code>` strict total, the oracle count and the facet count
  agree;
- `language_present`, `language_unmapped` and the unmapped list match the
  corpus.

### Measurement (not a pass/fail test)

An ignored test builds a synthetic generation of at least one million
records with terms matching about 100, 10 and 1 percent, and records wall
time for `rank` alone and `rank` plus facets, per filter state, with one
search thread. Results go in this change as `measurement.md` and inform D2.
It is a mechanism measurement on a development host, in the sense of the
`library-capacity` spike. It does not establish host fit.

## Spec deltas this design implies

For the builder to write; listed so the reader can check coverage.

- `serve-http` ADDED: library facet parameter and answer shape; facet count
  semantics (Decision 1, P1 to P5); facet limit and `null`; language alias
  table and normalization version (the server derives the codes).
- No MODIFIED requirement is needed. Every `.7` requirement stays true as
  written: validation, filtered count semantics and "no alias resolution".
- The in-flight `ingest-crawler` requirement says the reader maps "tested
  eng/English and ara/Arabic aliases". The new table is a superset, so that
  sentence stays true. Prefer an ADDED requirement here over a MODIFIED one
  on text that is not living yet (fact 9). If the builder chooses MODIFIED,
  `add-library-metadata` and `add-library-search` must fold first.
- ADR: one short ADR-008 (facet semantics, limit, normalization 2), written
  at act.

## Handoff to `.10` (add-library-filters)

- Send `facets=language,year` with `mode=library` on the first page of a
  ranked query. Omit it on later pages and on title retry.
- Build the language choices from `facets.language.values`. Send the `code`
  values back in `language`. Do not send names or three-letter codes.
- A count says how many results carry the value when this dimension is not
  filtered. It is not the number of results after the click. Do not present
  it as one, and do not add counts up across languages.
- Read `strong_total` and `weak_total` on the facet. When `weak_total` is
  above zero the counts include weaker matches.
- With no filter on a dimension, its facet describes exactly the list on
  screen.
- `unknown` records disappear under any filter on that dimension. Say so
  when a filter is on; the number is often most of the results.
- Three distinct states: dimension object (a missing code or decade is
  zero); dimension `null` (too broad, show the controls without counts);
  `facets` key missing or `null` (old server or generation restart, show the
  controls without counts). Year inputs and a typed language code must keep
  working in all three.
- Selected languages come from `library.filters.languages`, which may hold a
  code the facet does not list.
- Year: `min`/`max` give the extent for a range control; `buckets` give
  decade counts. Send `year=LO-HI`. Do not assume ten-year buckets.
- Unchanged from `.7`: no year or language without a query; exact answers
  ignore both; blank parameters are 400; `truncated: "generation"` restarts
  at offset 0 and facets are fetched again.
- `counts` is still the fully filtered mediatype count. There is no
  self-excluding type facet; keep every hall navigable without a count.

## Resolved decisions, evidence and act obligations

Orchestrator Decisions 11/12 in steer.md adopt D1–D6: neighbouring-request distributions with own tiers, opt-in runtime per-tier limit provisionally 1,000,000, exact canonical query codes, full pinned two-letter source, bounded internal diagnostics and normalization-v2 rebuild with temporary title retry. No unresolved design fork remains.

H1 is supported by source inspection of the pinned Tantivy 0.27 collector/scorer and optional/multivalued fast-column APIs (preparation-evidence.md). Runtime sentinel/early-stop behavior under multiple segments/threads remains an act test obligation. Respect live-document bits when iterating scorers. If the mechanism fails, count-first can preserve the threshold contract while adding a pass; do not silently return partial counts.

H2 latency/host-fit is not asserted. Decision 11 permits the provisional threshold, subject to the local broad-query measurement owed in act and representative .11 verification. Record the corpus, matches, per-tier visited counts, wall time, settings and memory interpretation. Lower the runtime threshold if the local evidence indicates it. No production sizing or host guarantee follows from a synthetic run. Limit 0 returns null for any nonempty tier but may return exact empty distributions for empty bases.

H3 is resolved by pinned source and explicit data reuse terms, not an assumed LOC public-domain grant. The reviewed source exactly matches the local JSON; alias simulation yields 601 distinct aliases including scc->sr, no conflicting mappings, and 24 mapped/2 unknown measured feed values. See preparation-evidence.md and evidence/feed-language-expectations.json. Source/notice/license must accompany product vendoring after acceptance.

Diagnostics are explicitly bounded: at most 4096 keys, each clipped to 64 UTF-8 bytes before retention, with clipping/collision semantics disclosed. Track unknown raw value observations (including unknown values in mixed known/unknown arrays); first 4096 distinct clipped keys are retained without eviction; subsequent untracked occurrences increment untracked. Count aliases/known codes before diagnostic clipping. Return at most 32 tracked keys ordered by descending count then key bytes, with a diagnostic-clipped observation counter. This is a bounded sample of unmapped values, not the global top 32 when saturation occurs. language_present counts bound rows with present language; language_unmapped counts such rows with no derived code, so it is distinct from raw diagnostic observation counts. Logs expose only aggregate counters and saturation/clipping counts.

Upgrade/rollback and cost tests, live-column/early-stop tests and the independent oracle are owed in tasks.md; no Rust implementation or measurement fixture was created during preparation. Fresh review remains required.

## Limitations

- Counts are exact for the generation's normalized values only. Sparse
  language and date coverage in the source is not repaired; `unknown` makes
  it visible.
- The alias rule is exact-match. Delimited or decorated values
  (`eng; fre`, `english-handwritten`) stay unknown until a measured feed
  justifies a rule and another version bump.
- Languages without a two-letter code are unknown at launch.
- The facet limit bounds matches, not postings traversal, and has no
  measured default.
- Facets are computed in addition to `rank`, not fused with it, because the
  ranking file is frozen. Fusing would save one or two passes and needs a
  re-freeze.
- The selection rule exists twice. The guards in Decision 7 detect drift;
  they do not remove the copy.
- Every statement about cost is local reasoning. Host fit, cold cache,
  rebuild duration and the upgrade outage belong to `.11`.
