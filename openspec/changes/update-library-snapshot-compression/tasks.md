# Tasks

- [x] `library-format`: version 2 writer, reader for versions 1 and 2, tests for round trip, corruption, wrong length and version 1 compatibility
- [x] `index-crawler`: compressed spool, version 2 seal, refusal of a version 1 checkpoint, tests
- [x] `index-server`: library tests pass on version 2 sources; the index suite builds from version 2 and the other library suites keep version 1 fixtures
- [x] Measure stored bytes per row on the retained real sample and record it in the finding
- [x] Fresh review before fold

- Review ([reviews/review.md](reviews/review.md)): accept. Applied: release the verification decoder before the second pass; an older checkpoint whose snapshot is already installed is cleaned up, not refused; wording on index availability across a version change and on stream framing.
- Measured on 2,023,904 real rows: 77.2 bytes a row short, 143.3 with descriptions, digests equal to the uncompressed form.
- Not tested: a real uncompressed version 1 spool (the refusal test edits the version field), and the 128 MiB decoded page bound.
