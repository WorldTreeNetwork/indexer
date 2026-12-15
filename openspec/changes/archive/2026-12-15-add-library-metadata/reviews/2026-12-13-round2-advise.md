# Advise round 2: add-library-metadata

> **ADVISE:** accept
> **READER:** fable-arch-review
> **SPAWN:** fresh T3 delegate (no spawn dir; reader session 0c15e9ce-0b6c-4426-8abc-7e48df8da931)

Route: fable-arch-review, durability blast, medium effort. Fresh session; it did not write round 1 or any part of the change. Final author: OpenAI/Codex driver, over a Fable 5.2 initial draft.

Contract accepted (working tree, uncommitted; sha256 prefixes): `design.md` 9aa571f20666, `specs/ingest-crawler/spec.md` 7662a980e3a3, `steer.md` 1695cf8c4ce4, `proposal.md` 290896f3df4f. `tasks.md` was 3872881e441c before this reader closed the marker. Any later edit to `design.md` or the delta spec is a new contract and needs a new read.

Scope accepted: bounded local implementation only. Full sweeps with short and prose projections, a network-free `crates/library-format`, no delta, no GC, no production run. Capacity, live-service fidelity and coverage stay with indexer-2h4.11 and were not judged.

All six round 1 findings are answered in both `design.md` and the delta spec. What remains is a short list of constants and edge outcomes where the text has one natural reading. None changes which rows survive a seal or what the head commits. They are listed under "Pins for ADR-005" so the builder records the reading it took.

## The six findings

| # | Round 1 finding | Verdict | Where it is answered |
|---|---|---|---|
| 1 | Stale-row retention undefined, a row could be permanent | Resolved | Retention is dropped. `design.md` "Identity and stale rows": every completed sweep replaces whole rows regardless of source timestamps, and source update time is evidence, never a winner clock. Spec "Library full replacement and identity" and scenario "stale timestamp and clearing" test the far-future case directly. |
| 2 | Row schema does not say what is stored | Resolved | "Durable schema" names the version 1 row: identifier, 20-byte btih, `source_updated` list, bounded source lists for creator, subject, date and language, and an acquisition-reduced description. Year and language code are derived at read under a normalization version. An alias fix needs a local rebuild, not a new sweep. The requested, present, malformed and clipped states are stored per field. |
| 3 | Later sweep with a different query or projection | Resolved | Head records query and projection. A differing sweep refuses without `--replace`, which starts a new lineage and never touches an in-flight sweep. Lineage is defined as a random identity for one fixed query and projection history. Scenario "incompatible inputs" covers both the checkpoint and the installed head. |
| 4 | Oversize response has no outcome | Resolved | 64 MiB default, enforced while reading at limit plus one byte, immediate resumable stop that names a smaller `--page-size`, one attempt, no rejection retries. Scenario "oversized body". Page size may shrink on resume, so the advice is actionable. |
| 5 | Membership and living-requirement scoping | Resolved | Missing identifier or invalid 40-hex btih is skipped and counted. Default query is `*:*`. "Library command isolation" states that "Crawl command", "Record normalization" and "Fresh scrape request" govern `full`, `refresh`, `rollup` and `pubkey`, and that the library command follows its own field list. |
| 6 | Delta spec too coarse | Resolved | Six requirements with ten scenarios. The independence scenario now has observables (byte-identical `fields` requests and packs, nothing created in data or state, no key read). Seal crash boundaries, corrupt source, shrink guard, changed inputs and the three description states each have a scenario. |

## Checks made against the tree

- Steer Decision 4 says "Restrict stale-row reuse to the same identity". No reuse at all is inside that restriction, so the dropped retention does not reopen steer.
- With retention gone, a seal needs only the installed row count, which the head carries. A damaged prior snapshot body no longer blocks a new seal.
- `publicdate` and `addeddate` are requested but not stored. That is correct: the canonical membership check uses them for date-range queries (`crates/index-crawler/src/scrape.rs:426`), and the library reuses that check.
- The spike samples (`docs/spikes/library-feed/*-prose.json`, 400 rows) carry `description` as a string wherever it is present (394 rows) and `subject` as a string or a list. The "scalar strings become one-element lists" rule matches the feed.
- The shrink boundary matches the living "Shrink guard" requirement: 9 of 10 passes, 8 of 10 refuses.
- ADR-005 is free in `ARCHITECTURE.md` (001 to 004 are taken).
- The three living requirements named in "Library command isolation" exist under those titles. The living "Crawl command" text lists four commands and does not say "only", so the ADDED requirement does not contradict it.

## Pins for ADR-005 (not owed)

Each has one natural reading. Record the reading in ADR-005 so it is not rediscovered.

1. **Identifier bound.** "Reject an oversized identifier as a bad row" gives no size and no outcome. Read it as skipped and counted, like a missing identifier, with the bound as a codec constant. Do not treat it as a page rejection: one bad item would then stop every sweep after eight attempts.
2. **`source_updated` content.** Read it as the `oai_updatedate` values as received. `publicdate` and `addeddate` serve membership only.
3. **Description that arrives as an array.** Under "unexpected optional types are absent and counted" it is stored as not present with the malformed flag set. The samples show no such row. If 2h4.11 finds them in number, that is a version 2 question, since description reduction runs at acquisition.
4. **Shrink refusal.** Follow the canonical precedent: the fetched sweep stays on disk, and a rerun with `--allow-shrink` seals it without fetching again. `--allow-shrink` is not a resume input, so it does not trip the changed-input refusal. `--replace` to a narrower query still meets the guard and needs both flags.
5. **Abandoning an in-flight sweep.** There is no command for it, as in the canonical crawler. The stated recovery is to move the directory aside. Say that in the ADR, and that the installed head and its snapshot can be copied into the clean directory.
6. **Generation across `--replace`.** Not stated. Keep it increasing across lineages, and have consumers key on the digest.
7. **Verify on open.** Every reader open hashes the whole snapshot. That is the right default for an unsigned file; its cost at corpus scale belongs to 2h4.11.

## Scenarios worth adding during act (not owed)

- A permitted `--replace` over an installed head: new lineage, old snapshot untouched.
- A reader case for the alias table and year derivation. The design's Verification paragraph lists both; the delta spec has no scenario for them.

## Disposition

`disposition: pass`. "Fresh advise after preparation" is closed on `tasks.md` against the contract hashes above. The round 1 owed boxes were already checked by the author and are confirmed here. This reader wrote only this file and that one checkbox. No implementation, commit or delegation was done. `design.md` has no "Unverified hypotheses" section, so nothing needs a spike before act.
