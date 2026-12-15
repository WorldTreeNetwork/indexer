# Advise round 2: add-library-search

> **ADVISE:** send-back
> **READER:** fable-arch-review
> **SPAWN:** fresh T3 delegate (review sub-agent, new session; route fable-arch-review, protocol blast, medium effort)

Author of record: Codex (OpenAI), reconciling a Fable 5.2 draft. Reader:
Fable 5.2 in a fresh session with no author context. Banner is ACTIVE BUILD.
This reader wrote only this file and two owed boxes in `tasks.md`. No code,
commit, delegation, fold or push.

Four of the six round-1 fixes are complete (F3, F4, F5, F6). F1 and F2 each
leave one wire fact undecided. Both are one-sentence amendments to the delta.
`Fresh advise after preparation` stays open. This is the second send-back, so
it returns to the orchestrator.

## Contract reviewed (SHA-256)

| File | SHA-256 |
| --- | --- |
| `proposal.md` | `e47b8c915a63ba645a95c3092685c7c35d36bc7ce167487b776060178eaeecf4` |
| `design.md` | `0785c96b9b3f8d4eed33c8964f9f129391bf5ba1eb008df8145cc77e2e9c0b52` |
| `steer.md` | `35c7d3b6b8cb92efb5fecbe612d53daeb8ee447b00b8ecd738f6cedac4a69c44` |
| `tasks.md` (as read, before this round's owed boxes) | `93bd0be1709665064f7a98694576892deb4e2931dd95759ffc6049a6ecc2677d` |
| `specs/serve-http/spec.md` | `b90df5c7e4956425a900f278ad889c2bed0ccd2a3687cd5878d8daa23629a0dc` |
| `reviews/2026-12-15-advise.md` (round 1) | `502e8467243b4cc5c68f81a5881e143b10d6f8f8038396ed00c34904f607910e` |
| `crates/index-server/src/library/ranking.rs` (frozen, unchanged) | `74c02c25921ff09cb1e85ee76c1ea0522806cde9b50833703865d998ecc53c3d` |

Code read at `9172e13`. `proposal.md`, `steer.md` and `ranking.rs` are
unchanged since round 1. `design.md` gained the "Round-1 protocol amendments"
section and edits to Decision 3, the `.8` handoff and the ADR line. The delta
was rewritten.

## The six fixes

| Fix | Result | Where |
| --- | --- | --- |
| F1 `type` over 128 bytes is 400 | Partial: never 500 holds, placement is undecided (R2-1) | delta lines 23, 26–28, 49; design line 536 |
| F2 wire facts in the delta | Partial: all carried except the `library.filters` shape (R2-2) | delta lines 4, 32, 40, 49, 62, 75 |
| F3 spacing and scenarios | Done | delta, all 11 scenarios |
| F4 cache headers | Done | delta line 23; design line 536 |
| F5 upper-case and empty filter edges | Done | delta lines 23, 25–29; design line 536 |
| F6 title retry restarts at offset 0 | Done | design lines 114–115, 456–457; delta line 32 |

**F3.** No fused numbers or codes remain in the delta. Each scenario round 1
asked for is present: invalid mode and unchanged defaults (lines 6–10),
no-token filters (17–20), bad filter values (25–29), depth and budget
(51–54), equal-identity paging (42–46).

**F4.** Library 200 answers send `no-cache`, which matches `respond` in
`search.rs:315-316`. Library parameter 400 and the 503 send `no-store`.
Default-mode headers are stated unchanged.

**F5.** Upper-case codes are lowercased and echoed lowercase. An empty or
whitespace-only `year` or `language`, and an empty list item, are 400.
Validation is step 1 of Decision 2, so an empty value is 400 even on an exact
lookup and the step-4 question from round 1 is settled. The language bounds
(32 codes, 16 characters each) are inside what `rank` accepts (32 values, 128
bytes each, `ranking.rs:137-148`).

**F6.** "Restart at offset 0" is in Decision 3, the `.8` handoff and the
delta's retry sentence.

**F2, the carried part.** Present in the delta: `ranked`, `total_is_lower_bound`
and `search_sequence` for success, depth and mismatch; the busy and budget
values; mismatch `total: 0` with zero tier totals; `truncated: depth`; the
4096-byte, 16-token and 16-term bounds; the tier rule; the creator bounds and
`creators_truncated`; the closed `matched` set, `title_plain` as `title`, the
`year` rule and empty `fields`; `source_generation`; `x-manifest-sequence` on
the 503; Torznab untouched.

## Findings (owed)

**R2-1. The `type` bound's place in precedence is undecided, and two
requirements disagree (F1 residual).** `rank` is no longer reachable with an
oversized `type`, so "never 500" holds. What the delta does not say is whether
the check runs for every `mode=library` request or only on the ranking path.

- Delta line 23: "Library SHALL reject … type above 128 UTF-8 bytes with JSON
  400 before rank."
- Delta line 4: exact "type behavior SHALL remain independent of library
  availability" and "Ordinary halls and empty queries SHALL inherit all
  existing behavior and field values."

For `?mode=library&q=<identifier>&type=<129 bytes>` and
`?mode=library&type=<129 bytes>`, line 23 gives 400 and line 4 gives today's
200 (`search.rs:166-172` and `176-180` accept any length). Design line 536
suggests a mode-wide check on the raw value ("including when aliases
all/unclassified would normalize it") but does not say so, and Decision 5
(lines 176–180) and Decision 8 (line 250) still carry the round-1 text. Pin
one: either "validated at step 1 for every `mode=library` request, on the
value as `<raw or trimmed>`, including exact and hall" or "only at step 5;
exact and hall keep today's behaviour". Add the chosen case to the scenario
at delta lines 25–29.

**R2-2. The `library.filters` echo has no shape (F2 residual).** Round 1 owed
"the `library.filters` echo shape". The delta says "normalized filters" (line
40) and "echo normalized library.filters" (line 75). The only shape is the
design example, `{ "type": null, "year": null, "languages": ["en"] }`, and no
file says what `year` looks like when it is set. `.8` is told to render what
the server applied, so it must parse this value. Pin in the delta:

- the three keys `type`, `year`, `languages`;
- `year` when set (string, pair or object) and how `LO-` and `-HI` are echoed
  (open, or closed to 1 and 9999);
- `type` for `unclassified` (`""` or the word) and for `all` or absent
  (`null`);
- `languages` as the deduplicated lowercase list, `[]` when not supplied.

## Notes (not owed; author's call)

- **Other 400s in library mode.** Title 400s send no `Cache-Control`
  (`search.rs:58-64`). The delta pins `no-store` for "library parameter 400".
  It does not say which of these the unknown-`mode` 400 and the inherited
  `offset`, `limit` and 16-token 400s on a `mode=library` request are. A 400
  is not heuristically cacheable, so either answer is safe.
- **Design reads in two layers.** Decisions 5 and 8 keep their round-1 wording
  and line 536 overrides them. The delta is what folds, so this is tolerable,
  but a reader of the archived design has to know the later section wins.
- **Lost spacing outside the delta.** Design lines 531–538 and
  `proposal.md` still have `within1..9999`, `offset0`, `JSON400`, `line654`,
  `Decisions7/8`, `FACTs1–12`, `through9172e13`. F3 covered the delta only.
- **Empty filter values differ from `type` and `mode`.** `type=` and `mode=`
  empty mean "not supplied"; `year=` and `language=` empty are 400. A form
  that submits blank fields will get 400. The `.10` handoff line (design
  489–490) should say to omit them.
- **Language count.** "1..32 codes … then deduplicated" does not say whether
  32 is counted before or after deduplication. Both are within the `rank`
  bound.
- **Delta key names.** Line 62 describes context fields in prose ("metadata
  state", "language codes") and does not list the `metadata` values `bound`,
  `absent`, `mismatch` or the `tier` values. The design table (lines 290–299)
  has them. Naming them in the delta would match the living title
  requirement's level of detail.
- Round-1 notes on stale-costs-a-permit, 400 versus 503 precedence, rebuild
  churn and rendering `creators` as text still stand as notes.
- The ADR placement note is resolved: design line 502 now says "during act",
  matching proposal and tasks.
- `design.md` has no `## Unverified hypotheses` section; nothing for `run` to
  spike before act.

## Result

- `disposition: task-red` (send-back, not infra).
- Second send-back: returns to the orchestrator. After `change` amends R2-1
  and R2-2, the contract needs a fresh `fable-arch-review` session; that
  reader checks `Fresh advise after preparation` on accept.
