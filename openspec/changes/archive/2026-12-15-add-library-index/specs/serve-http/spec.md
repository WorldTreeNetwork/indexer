## ADDED Requirements

### Requirement: Optional combined library index
The server SHALL provide an explicitly configured derived library index, independent of signed formats and title index files. Without configuration it SHALL create no library task, files or reader and preserve existing behavior. One combined document SHALL represent each visible signed record, joining metadata only on exact identifier and infohash equality. Orphan rows SHALL create no document.

#### Scenario: absent and mismatched metadata
- GIVEN visible records with missing metadata, changed btih and one orphan metadata row
- WHEN built
- THEN all visible records have one document, only exact bindings are enriched, and the orphan is absent

### Requirement: Library schema and bounded evidence
Library SHALL preserve creator boundaries, stemmed and unstemmed title signals, typed year/language filters, unknown source evidence and clipping flags. Description frequency postings SHALL be separately switchable and effectively absent for short sources; prose snippets SHALL NOT be stored. Versioned format caps SHALL bound evidence and values. Reader SHALL expose generation identity, fields/analyzers, filters, hit binding and field/term evidence without Archive calls. Ranking and HTTP policy remain separate.

#### Scenario: typed filters and description switch
- GIVEN bound rows with known and unknown years/languages
- WHEN built with description off then on over prose and short sources
- THEN typed filters exclude unknowns and description terms match only the effective-on generation

### Requirement: Library resource configuration
Enabled library SHALL require positive generation-byte refusal threshold and finite positive maximum lag, validated finite thread/heap settings and bounded rebuild frequency. One build SHALL stream bounded batches and yield to title full rebuilds. Byte thresholds SHALL be checked at batches and commit/merge boundaries, with no hard peak-disk guarantee.

#### Scenario: refused generation
- GIVEN a build exceeding its byte threshold
- WHEN refused
- THEN no candidate reader is published and the prior compatible reader remains subject to its lag bound

### Requirement: Library input compatibility and freshness
Library SHALL require matching publisher and exact manifest identity at equal sequence; trailing catalogue input SHALL require verified unchanged-segment append history or equivalent continuous proof. Rollback ahead, foreign or unprovable history SHALL refuse publication. Source lineage and normalization SHALL match; source generation SHALL NOT be ahead and equal generation SHALL require matching digest and sweep. Publication SHALL revalidate inputs. All source/catalogue changes SHALL trigger coalesced full replacements without endless rebuilds on a static target. Trailing or runtime-source-failure readers SHALL expire using a conservative persisted build-start lag origin that SHALL NOT reset across restart or repeated stale reads. Current readers SHALL NOT expire merely from age. Startup SHALL expose no reader without a validated source. Title service SHALL remain independently usable.

#### Scenario: conflict and rollup
- GIVEN a candidate built before catalogue append or rollup
- WHEN publication revalidates
- THEN proven append history permits publication and schedules follow-up, while missing held segments or equal-sequence conflicting manifest refuses it

#### Scenario: lag survives restart
- GIVEN a trailing or runtime-source-failure reader
- WHEN lag exceeds the configured bound, including after restart
- THEN library becomes unavailable without resetting lag, while an unchanged current reader remains usable

### Requirement: Library verified publication and rollback
Library SHALL commit immutable generation data as unverified, reopen and verify checksums, counts, schema and bounded probes before a tested payload-only verified commit and durable directory sync. Only verified compatible generations SHALL answer. Snapshot and reader SHALL publish under one edition gate. Active and rollback generations SHALL remain pinned while in use. Source rollback SHALL reuse a retained verified generation only when input compatibility holds; otherwise rebuild. Failed/interrupted/corrupt builds SHALL NOT replace a usable generation.

#### Scenario: metadata replacement and deletion
- GIVEN unchanged catalogue with newer metadata then a catalogue deletion
- WHEN full replacements complete
- THEN cleared fields vanish, generation changes and the deleted identifier has no document

#### Scenario: interrupted build and rollback
- GIVEN a usable generation and a candidate interrupted before verification or after verified disk commit
- WHEN restarted against validated inputs
- THEN only verified compatible generations answer and restoring prior source can select retained compatible generation

### Requirement: Library published-reader withdrawal
Every edition composition SHALL attach a library reader only with Paired or proven Ancestor catalogue compatibility. Library reader acquisition SHALL internally enforce finite lag even without reload events; expired or incompatible readers SHALL be unavailable before any searcher access. Title-reader carry-forward behavior SHALL remain unchanged. The persisted lag origin SHALL be captured before either build input is pinned and stored in the first commit, unchanged by stamping or restart.

#### Scenario: post-publication rollup and clock expiry
- GIVEN a published library reader
- WHEN adopted catalogue rollup removes its provable segment history
- THEN the composed edition has no library reader
- AND when a compatible trailing reader crosses its lag deadline without reload, library acquisition returns unavailable

### Requirement: Library verification stamp preserves verified data
After the data writer finishes all merges, library SHALL verify its immutable segment data. A separate payload-only stamp writer SHALL use NoMergePolicy and finish before final sync. Stamp SHALL NOT alter segment identities or data files; the implementation SHALL test that invariant before relying on the verified flag.

#### Scenario: verified stamp is metadata only
- GIVEN a verified unverified-flag commit with multiple segments
- WHEN the no-merge stamp writer commits verified:true
- THEN segment identities and all segment data filenames/checksums are identical and only commit bookkeeping differs

#### Scenario: unconfigured default
- GIVEN no library source configured
- WHEN server starts and reloads
- THEN no library task/directory/reader is created and existing title and Torznab behavior stays unchanged
