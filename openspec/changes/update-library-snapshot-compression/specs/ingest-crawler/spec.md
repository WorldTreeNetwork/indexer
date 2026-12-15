## MODIFIED Requirements

### Requirement: Library resume and lineage
<!-- base: 6b2b1757f7427fbd2af60000d0ff818832a84e61 openspec/specs/ingest-crawler/spec.md -->
Library SHALL hold one nonblocking writer lock. It SHALL durably write accepted pages, zstd-compressed, before advancing its atomic checkpoint; the checkpoint chain SHALL cover decoded page bytes. Resume SHALL refuse a checkpoint written by another format version before fetching, naming a clean directory as the remedy, unless that sweep's snapshot is already installed, in which case it SHALL only remove the leftovers. Resume SHALL refuse changed URL/query/projection and MAY decrease page size. Head SHALL record query and projection. A new differing sweep SHALL require --replace, creating a new random lineage; --replace SHALL NOT change an in-flight sweep. Lineage SHALL identify one fixed query/projection history. Sweep identity SHALL persist before fetching.

#### Scenario: interrupted sweep
- GIVEN a stable multi-page source
- WHEN interrupted after a durable page and resumed
- THEN rows equal uninterrupted acquisition without duplicates

#### Scenario: incompatible inputs
- GIVEN a checkpoint or installed head
- WHEN query or projection changes without permitted replacement
- THEN library refuses before fetching or changing checkpoint/head

#### Scenario: older checkpoint
- GIVEN a checkpoint of format version 1 with uncompressed pages
- WHEN library resumes
- THEN it refuses before any request and leaves checkpoint, pages and head unchanged

### Requirement: Library atomic snapshots
<!-- base: 6b2b1757f7427fbd2af60000d0ff818832a84e61 openspec/specs/ingest-crawler/spec.md -->
Library SHALL stream sorted accepted rows into one immutable versioned snapshot stored zstd-compressed, verify its SHA-256, count and order, then atomically replace and fsync the unsigned head as the sole commit point. The SHA-256 and count SHALL cover the decoded stream and the head SHALL record the stored file length. Readers SHALL open both the uncompressed version 1 form and the compressed version 2 form, SHALL verify the stored length and the complete decoded snapshot before yielding rows and expose generation, digest and normalization version. Corruption SHALL fail closed; recovery SHALL require an operator restoring files or starting a clean directory, never guessing. Snapshots previously installed SHALL remain untouched.

#### Scenario: seal crash boundaries
- GIVEN a completed fetch
- WHEN killed after snapshot rename before head install, or after head install before cleanup
- THEN resume installs that sweep once with one snapshot name and one generation increment

#### Scenario: corrupt source
- GIVEN a corrupt head or referenced snapshot
- WHEN opened
- THEN an explicit error is returned and no rows are yielded; a clean-directory sweep can recover independently

#### Scenario: compressed round trip
- GIVEN a sealed version 2 snapshot
- WHEN opened
- THEN rows, count and digest equal those of the same rows written uncompressed, and the stored file is smaller

#### Scenario: damaged compressed stream
- GIVEN a version 2 snapshot truncated or altered while keeping or changing its length
- WHEN opened
- THEN an explicit error is returned and no rows are yielded

#### Scenario: version 1 still reads
- GIVEN an installed uncompressed version 1 snapshot
- WHEN opened by this reader
- THEN it verifies and yields the same rows
