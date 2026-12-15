## ADDED Requirements

### Requirement: Versioned full two-letter language normalization
The network-free library-format reader SHALL use normalization version 2 and the pinned iso-codes JSON described in this change's provenance evidence. The source contains 183 alpha-2 entries and SHALL retain original attribution, LGPL-2.1-or-later license and source notices when vendored, distinct from Rust code licensing. Exact aliases SHALL include canonical alpha-2, terminologic alpha-3, bibliographic alpha-3 when present, semicolon-separated English name variants and variants with one trailing parenthetical removed, plus measured scc to sr. Input SHALL trim and ASCII-lowercase, without prefix matching, delimiter splitting or comma shortening. Conflicting aliases SHALL fail table validation and never choose an arbitrary code. Unknowns, non-two-letter languages, mul/und/zxx/mis and decorated/delimited names SHALL stay unknown with raw source evidence unchanged. Canonical outputs SHALL be deduplicated and source year normalization SHALL remain unchanged.

#### Scenario: measured aliases and conservative unknowns
- GIVEN all distinct raw language values from the bounded feed sample and negative decorated/multilingual values
- WHEN normalized
- THEN the pinned expectation matrix yields 24 mapped and two unknown distinct feed values, bibliographic/terminologic aliases agree, and unsupported values stay unknown

### Requirement: Bounded internal normalization diagnostics
The derived index payload SHALL count bound language-present rows, bound present rows without any code and known-language rows separately. Unmapped raw observations, including unknown values in mixed arrays, MAY be retained only in bounded internal diagnostics: at most 4096 keys clipped to 64 UTF-8 bytes before retention, no eviction, at most 32 reported tracked keys sorted count-descending/key-ascending, with untracked-observation and clipping counters. Clipped-key collisions SHALL aggregate and be disclosed. Diagnostic counts SHALL NOT be described as a global top set after saturation or as row counts. Logs SHALL contain aggregate counters only, never raw/clipped value labels. HTTP SHALL contain no unmapped labels or diagnostic payload. Source evidence SHALL NOT be modified by diagnostic clipping.

#### Scenario: diagnostic saturation and privacy
- GIVEN more than 4096 distinct unmapped values and mixed known/unknown language arrays
- WHEN indexed
- THEN retained keys/list/bytes stay bounded, clipping/untracked counters disclose losses, row counters retain their separate meaning, and no raw label appears in logs or HTTP
