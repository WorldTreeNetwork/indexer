## ADDED Requirements

### Requirement: Shareable library filters
The website SHALL support language codes and inclusive year Y, LO-HI, LO- and -HI filters alone or together on nonblank library queries. Applied filters SHALL live in shareable URLs, restore on back navigation, survive paging, sorting and hall navigation, and be clearable from empty or failed results. Applying or clearing filters SHALL reset page and identity. Blank inputs SHALL be omitted. Blank or punctuation-only browse SHALL NOT send metadata filters. Exact results SHALL disclose filter bypass. Title retry SHALL remove metadata constraints, facets and identity and restart offset zero.

#### Scenario: constrained discovery and recovery
- GIVEN astronomy results
- WHEN a reader applies language and year, shares the URL, navigates back or clears constraints
- THEN the URL restores applied constraints, library requests carry them, and changes restart at the first page

### Requirement: Honest optional filter distributions
The website SHALL request facets=language,year on library queries and keep manual controls usable without counts. It SHALL distinguish zero counts, unknown metadata and unavailable distributions. Per-dimension distributions SHALL be labeled as matching scopes with only that dimension removed, not destination totals; language counts may overlap and filters may change blending. Missing counts SHALL NOT disable filters or fabricate zeros or All destination totals.

#### Scenario: missing distribution
- GIVEN absent or null facet dimensions
- WHEN the reader enters or clears a supported filter
- THEN filtering remains possible and the interface identifies unavailable counts without implying zero results
