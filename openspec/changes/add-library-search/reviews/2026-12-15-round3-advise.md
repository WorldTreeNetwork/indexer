# Advise round 3: add-library-search

> **ADVISE:** accept
> **READER:** fable-arch-review
> **SPAWN:** fresh T3 delegate (review sub-agent, new session; route fable-arch-review, protocol blast, medium effort)

Author of record: Codex (OpenAI), reconciling a Fable 5.2 draft. Reader:
Fable 5.2 in a fresh session with no author context. Banner is ACTIVE BUILD.
This reader wrote only this file and checked `Fresh advise after preparation`
in `tasks.md`. No code, commit, delegation, fold or push.

R2-1 and R2-2 are both settled, in the delta as well as the design, and the
new text agrees with the code it has to sit beside. Nothing from rounds 1 or 2
regressed. The contract below is accepted for act.

## Contract reviewed (SHA-256)

| File | SHA-256 |
| --- | --- |
| `proposal.md` | `57957736553454162f00198a7557f37d7af7f2d7652d62de33cc3a97e75d491d` |
| `design.md` | `f5cb5f5546faad6487c9ce7e8f096e7b6ba43d3920734adc9af84bdaa44ea272` |
| `steer.md` | `c31718a03f516be573f3e7874ae723f189eb47a80c2009de4da6e22543218b27` |
| `tasks.md` (as read, before the marker was checked) | `4b143121f617ccb8c67377a45631bdf402e2c3811abe962ab4bca56c40aa0dae` |
| `specs/serve-http/spec.md` | `7d3294957baf84223d50547ca81f9811568139b6812268357c87e34765619558` |
| `reviews/2026-12-15-advise.md` (round 1) | `502e8467243b4cc5c68f81a5881e143b10d6f8f8038396ed00c34904f607910e` |
| `reviews/2026-12-15-round2-advise.md` (round 2) | `4faa08ab448aac8abdd5aca012538386283551b3815c8d6d78e3c18f1c35c538` |
| `crates/index-server/src/library/ranking.rs` (frozen, unchanged) | `74c02c25921ff09cb1e85ee76c1ea0522806cde9b50833703865d998ecc53c3d` |

Code read at `9172e13`. Since round 2: `steer.md` gained Decisions 9 and 10,
`proposal.md` had its spacing repaired and now cites Decisions 7–10,
`design.md` changed Decision 2 step 1, Decision 8 and the two closing
sections, and the delta changed in the requirements named below.
`ranking.rs` is byte-identical to the frozen hash.

## The two round-2 findings

| Finding | Result | Where |
| --- | --- | --- |
| R2-1 placement of the `type` 128-byte check | Settled | steer Decision 9; delta lines 4, 23, 29; design lines 64, 250, 535, 540 |
| R2-2 `library.filters` echo shape | Settled | steer Decision 10; delta lines 76, 83–87; design line 265 |

**R2-1.** The check now has one place and one input. Every `mode=library`
request validates the decoded `type` value as received, before trimming and
before alias conversion, at step 1, ahead of exact lookup, hall browse, the
empty query and ranking. More than 128 UTF-8 bytes is JSON 400 with
`no-store`.

- The two requirements that disagreed in round 2 no longer do. Delta line 4
  now reads "After mode-wide validation below, exact … precedence and type
  behavior SHALL remain independent of library availability" and "For valid
  requests, ordinary halls and empty queries SHALL inherit all existing
  behavior". Line 23 carries the rule. Line 29 carries the scenario: exact,
  hall and empty requests, padded aliases, multibyte values, and exactly 128
  bytes passing.
- "Never 500" holds. `mediatype()` (`search.rs:76-82`) only trims, so a raw
  value of at most 128 bytes gives a filter of at most 128 bytes, which is
  inside the `rank` bound (`ranking.rs:137-141`).
- Default and title mode are untouched: the check is keyed on
  `mode=library`, and delta line 4 keeps the ten-key answer and its cache
  behaviour for absent, empty and `title`.
- A padded alias such as `all` followed by 126 spaces is 400 in library mode
  and 200 in title mode. That is the stated consequence of checking the raw
  value, and the scenario names it.

**R2-2.** The echo has a full shape. `library.filters` always has three keys
when a ranked library object is present, including the generation-mismatch
answer.

- `type`: `null` for absent, blank or `all`; `""` for `unclassified`;
  otherwise the trimmed value. This is exactly what `mediatype()` produces
  today, and `""` is already the wire name for unclassified in `counts`.
- `year`: `null`, or `{min, max}` as inclusive integers. `Y` sets both, `LO-`
  closes to 9999, `-HI` closes to 1. This is the `(u16, u16)` pair `rank`
  takes, so the echo is what was applied.
- `languages`: lowercase, deduplicated in input order, `[]` when absent.
- The scenario at delta lines 83–87 fixes one concrete value
  (`{"type":"","year":{"min":1979,"max":9999},"languages":["en","ar"]}`).

## Round-2 notes that were taken up

- **Cache header on every library 400.** Delta line 23 now says all
  validation 400s on `mode=library`, including `offset`, `limit` and token
  errors, and the unknown-mode 400, send `no-store`.
- **Language count.** The limit of 32 is counted before deduplication (delta
  lines 23 and 87; design line 253). 32 input items is inside the `rank`
  bound either way.
- **Blank form values.** Clients are told to omit unused `year` and
  `language` (delta line 33; design line 488).
- **Context value names.** `tier` (`strong`, `weak`) and `metadata` (`bound`,
  `absent`, `mismatch`) are named in delta line 63.
- **Lost spacing.** `proposal.md` and the design's closing sections read
  cleanly now.

## Checks against earlier rounds

Read again in the current files and still in place: explicit mode with 400
for unknown values; exact precedence surviving an outage; the no-token filter
400; the 503 body, header and retry at offset 0; the mismatch answer with
`total: 0` and zero tier totals; busy and budget values; depth as
`min(configured, 10000)`; the tier rule on absolute rank; hydration from one
`Edition` with `Hit::binds`, drop without refill; the closed `matched` set;
filtered counts summing to `total`; Torznab not reading `mode`.

## Notes (not owed; author's or act's call)

- **Two "Decision 9" and "Decision 10".** The delta cites "orchestrator
  Decision 9 in steer.md" and "Decision 10 in steer.md" (lines 23, 76), while
  `design.md` has its own Decisions 9 (filtered counts) and 10 (context).
  A living spec that names a file in an archived change dir will read oddly
  after fold. Fold can drop the two "Following orchestrator Decision … in
  steer.md," clauses; the requirement text stands without them.
- **Design reads in layers.** Decision 5 (lines 176–180) still says "the
  filter bounds of Decision 8"; that now resolves correctly because Decision 8
  carries the `type` bound. Lines 535–540 restate rather than replace. The
  delta is what folds.
- **Year text edges.** The delta gives "decimal bounds within 1..9999". It
  does not say whether surrounding whitespace is trimmed (design line 535
  says it is), or whether leading zeros (`0079`) or a sign (`+1979`) are
  accepted. Pick during act and cover it in the bad-value test; rejecting
  sign and accepting leading zeros up to four digits is the plain reading.
- **Outage precedence.** The 16-analyzed-term check needs the reader, so a
  17-term query is 503 during an outage and 400 otherwise. Harmless.
- **Stale costs a permit.** `not_ready` is free; `stale` is found only after
  admission. `.11` should watch this during a lag-expiry outage.
- **Rebuild churn.** Every rebuild changes the paging identity. `.11` should
  watch the rate of `truncated: generation`.
- **Unsigned strings.** `.8` should render `creators` as text, as it is told
  to for `term`.
- `design.md` has no `## Unverified hypotheses` section; nothing for `run` to
  spike before act.

## Result

- `disposition: pass` (accept).
- `Fresh advise after preparation` is checked in `tasks.md` against the
  contract hashes above. Any later edit to the proposal, design, steer or
  delta reopens it.
- The four implementation tasks are unblocked for `act`. This reader did not
  start them.
