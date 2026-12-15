# Advise round 2: add-library-index (2026-12-14)

> **ADVISE:** accept
> **READER:** fable-arch-review
> **SPAWN:** fresh T3 delegate (review sub-agent session 259fd8d5-1c73-4dbf-8dac-27b52517640f; no spawn.py directory)

Route: fable-arch-review, schema blast, medium effort. Author of record: Codex (final), over a Fable 5.2 initial draft. This reader did not author or edit the change. It is a new session and holds no context from round 1 beyond `reviews/2026-12-14-advise.md`.
Repository HEAD at review: `6e64ba3`. Banner: ACTIVE BUILD.

## Contract reviewed (sha256)

| File | sha256 |
| --- | --- |
| `proposal.md` | `e8e5efd021fbfe528f87a50ae421c0194beb94584a5555016842dae375b73b06` |
| `design.md` | `726929d133c1d93902ff0f03769b5728055f36bc55ab5dddf86f4e88dd67aa8a` |
| `specs/serve-http/spec.md` | `cc42ca6d3862136905287d2edd7e20ae72ab90d9f2c7cead2bc2352287b49d50` |
| `steer.md` | `e0efd82102bb811f6ad67a718e28c835af4b39d237912e270b3cf945a64da641` |
| `tasks.md` (before this review checked the marker) | `f87f087f80a2fc50e368a736da9ff565cf6c5aa3bd70ec168d9cb024e5ad5a2c` |
| `reviews/2026-12-14-advise.md` (round 1) | `ec288880d20e7bf07f4c095d139e80897248364904d8bee57d027e2e7faefc05` |

`proposal.md` and `steer.md` are unchanged since round 1. `design.md` gained the section "Round-1 safety amendments (F1–F3)". The delta gained two requirements ("Library published-reader withdrawal", "Library verification stamp preserves verified data") and three scenarios.

## Scope of this read

Resolution of round-1 findings F1 to F3 only. Round 1 accepted the rest as written, and those parts of `design.md` and the delta are unchanged in substance.

## F1. Where a published reader is withdrawn: resolved

Round 1 asked for three things.

- **(a) Composition.** The design now states that every edition composition (adoption, title reader update, library swap) includes a library reader only after a `Paired` or `Ancestor` proof against that edition's snapshot, and that a rollup withdraws it in that same composition. The delta makes it a requirement and adds the scenario round 1 asked for (published reader, adopted rollup, composed edition has no library reader). Title carry-forward is stated as unchanged.
  Checked against code: the two composition sites are `state.rs:354` (`publish_ranked`) and `state.rs:474` (adoption). `relate` (`ranked/store.rs:95-132`) compares in-memory payload fields and descriptor hashes of the manifest's segment list and performs no IO. Running it under the edition gate does not break "adoption never waits on indexing". Round 1's worry about hashing under the gate does not apply.
- **(b) Lag at acquisition.** The design puts the lag check inside the library module's acquisition call, using the current clock and the pinned edition snapshot. A caller cannot reach the searcher of an expired reader, and expiry needs no reload event. The delta says the same ("unavailable before any searcher access"). `.7` is named as a consumer of the enforced call, not of a hint.
- **(c) Source change.** The design does not recompose the edition on a source change. It keeps source failure and mismatch status in the controller and consults it at acquisition. That is a different mechanism from the one round 1 suggested and it is equally safe: the reader is refused at the only point where it can be obtained. Accepted.

Withdrawal is monotonic. A reader dropped from a composition can return only through a library swap, which is itself a composition and needs the proof. A catalogue rollback behind the reader gives `NotUpdatable` ("index is not older than the manifest") and is withdrawn by the same rule.

## F2. Lag origin before pinning: resolved

The design fixes the order: build-start UTC is captured before either input is pinned, then the snapshot and source are pinned, and the timestamp is persisted in the first unverified commit. Restart and the stamp do not replace it. The delta carries the same sentence as a requirement. An input change between the timestamp and the pin now postdates the origin, so the bound is conservative.

The second half of round-1 F2 (state that a backward clock step smaller than the generation's age cannot be detected, and is accepted) is not in the text. The round-1 owed box did not include it, so it is not a send-back. It is carried as a note below.

## F3. Stamp writer and segment invariant: resolved

The design consumes the data writer (waiting for all merges), syncs and verifies, then opens a separate stamp writer with `NoMergePolicy`, commits only the payload, and consumes that writer before the final sync and reopen. The focused test compares `SegmentMeta` identities and every segment data filename and checksum before and after the stamp, and allows only commit bookkeeping to differ. A stamp that changes segment data fails verification and is not published. The delta has the requirement and a multi-segment scenario.

Checked against Tantivy 0.27.0: `NoMergePolicy` exists (`indexer/merge_policy.rs:24`). `schedule_commit` (`indexer/segment_updater.rs:467-481`) runs `purge_deletes`, `save_metas`, `garbage_collect_files`, then `consider_merge_options`. With no deletes and no merge policy, only `meta.json` and the managed-file list change. The mechanism is sound, and the test is the right guard for a later Tantivy upgrade.

## Notes (no box owed; carry into the act brief or ADR-006)

- **Set the merge policy before the commit.** `set_merge_policy` (`index_writer.rs:471`) must be called on the stamp writer before `commit`, because `consider_merge_options` runs inside the commit task.
- **Backward clock step.** "Future clock/backwards-clock anomalies withdraw conservatively" can only cover a build-start that lies in the future. A backward step smaller than the generation's age looks like a younger generation and cannot be detected. ADR-006 should say that this is accepted.
- **Misplaced scenario.** "Scenario: unconfigured default" sits under "Library verification stamp preserves verified data" in the delta. It belongs under "Optional combined library index". Move it before fold so the living spec attaches it to the right requirement.
- **Superseded sentence.** The "Identity, history and lag" section still ends with "Freshness status exposed through library API for .7". The amendment section overrides it (acquisition enforces, status reports). The act brief should cite the amendment.
- **Hold time of an acquired reader.** Acquisition checks lag once. The reader API should hand out the searcher per query, so a long-lived holder cannot keep answering past the bound. `.7` owns the call pattern.
- **Payload size.** Still open from round 1: the "complete library-format head" includes the `query` string, bounded only by the 1 MiB head read, and Tantivy rewrites `meta.json` on every commit and merge. Cap it or store a digest plus the compared fields.
- **Rollback reuse test.** Still open from round 1: cover both branches (reuse, and fall back to rebuild when the retained generation is expired).

## Disposition

`pass`. "Fresh advise after preparation" is checked on `tasks.md` against the contract hashes above. No owed boxes added. `design.md` has no `## Unverified hypotheses` section.
