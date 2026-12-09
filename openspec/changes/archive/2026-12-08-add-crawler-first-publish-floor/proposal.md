# add-crawler-first-publish-floor

> **ACTIVE BUILD**

**Rigor:** change

Authority: GRANT on indexer-a16 (human 2026-12-08, orchestrate the open beads).
Node indexer-vam. Preparation 2026-12-08: the bead still matches the living
shrink guard and the code that skips it when nothing is installed.

## Why
A first `full` has no installed count, so the percent shrink guard does not
run. The default query `*:*` has no item-checkable term, and a short or
foreign scrape can become the catalogue. An operator also has no command
for the 64 hex digits that `index-server serve --publisher-key` requires;
that public key is only stored in the state directory's `catalog.json`.

## What
- Capability `ingest-crawler`.
- Optional `--min-records`. It applies whenever the percent comparison
  cannot run: no installed manifest, or an installed manifest whose record
  count is zero. A `full` then refuses when the merged record count is
  below that floor. It does not apply over an installed manifest with a
  record count above zero, and `--allow-shrink` does not waive it.
  Omitting the flag keeps today's publish with no installed count.
- `index-crawler pubkey` prints `publisher-key` and the 64 lowercase hex
  digits of the signing key's public key. A `full`, `refresh`, or `rollup`
  that installs a manifest prints the same line. The 32 secret bytes are
  not printed and are not written into the data or state directory.

## Impact
- Capabilities: MODIFIED `Crawl command`, `Shrink guard`, and `Signing key handling` on `ingest-crawler`. ADDED `Publisher public key`.
- ADRs: none

## User journey & surfaces
No new UI because the operator still uses the `index-crawler` CLI, and
`index-server serve` is unchanged. Working: `pubkey --signing-key <file>`
prints the hex `serve --publisher-key` accepts, and a first `full` at or
above `--min-records` installs. Failed: a first `full` below the floor
exits non-zero and installs nothing; a missing or wrong-sized key file
exits non-zero and prints no public key. Empty: omitting `--min-records`
still allows a short publish when nothing is installed. Off: `refresh`,
`rollup`, and a `full` over a non-empty installed base ignore
`--min-records`.

## Out of scope
- Pack garbage collection (`indexer-4m3`).
- The 8-of-10 and 9-of-10 percent boundaries.
- Mirror mode (`indexer-guw`).
- A publisher-key command on `index-server`.
