# Tasks

- [x] `index-crawler`: `archive` module, `library-archive`, `library-restore` and `library --blob-door`
- [x] Tests against an in-process door that enforces the hash rule: idempotent upload, restore equality, wrong, damaged, overlong and unsafe blobs
- [x] End-to-end against the real `mjolnir-blob-door` with its memory backend
- [x] Fresh review before fold

- Review ([reviews/review.md](reviews/review.md)): accept. Applied: recorded hashes are validated before asking the door; the door client is built before the sweep; tests for unfinished-sweep directories and for refusing an unsafe bundle before fetching.
- End to end against `mjolnir-blob-door` (memory backend) with the real 290 MB, 2,023,904-row snapshot: archive 9.2 s, restore 9.5 s, snapshot and head byte-identical ([log](../../../../docs/spikes/library-scale/blob-door-e2e.log)).
- Not tested: `library --blob-door` after a live sweep with a failing door; the B2 backend; a door that stays connected and silent (no client deadline, by design for multi-gigabyte transfers).
