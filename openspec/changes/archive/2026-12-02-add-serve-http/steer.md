# Steer residue: add-serve-http

## DECISION 2 (orchestrator) — 2026-12-01 — cross-process manifest publication

Raised by advise round 2, R2-A (`reviews/2026-12-01-advise-r2.md`): two
`import` processes can both pass the freshness check against sequence n and
publish n+2 then n+1, and the shared `.manifest.ixsm.tmp` lets one expose a
partial manifest. The reload mutex covers only one server process.

Options: (a) an enforced exclusive OS advisory lock on `<data>/.publish.lock`
held from the freshness check through the manifest rename by every publisher
path · (b) a documented single-writer-per-data-directory rule, not enforced.

Chose (a). `store::Publisher` takes the lock with std `File::lock` (stable on
the pinned 1.95 toolchain, no new dependency); `import` and the public
`install_manifest` go through it; pack writers are only obtainable from a
`Publisher`, so ingest cannot forget the lock. The temporary manifest file has
a unique per-process name created with create-new and is removed on error.
The lock is advisory and released by the OS when the holder exits, so a lock
file left behind by a crashed process does not block the next publisher.

R2-B (no fork): existence and exact-length check in every import branch;
missing pack → verified creation; wrong-length pack → refused untouched with
the manifest unchanged; a matching-length pack under a descriptor identical to
the installed manifest's is not rehashed (immutable-pack trust premise), and
the spec says so. Small notes folded in: decode errors are 500; same-id
re-import is a no-op exception to newer-only; the overlapping-reload test
reloads at least once after n+2 is installed.

To undo: drop the lock and state a single-writer precondition; the on-disk
layout does not change.
