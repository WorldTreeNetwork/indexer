## Hall eligibility (orchestrator)

After exact lookup misses, browse a selected hall only when index_format::tokenize returns zero tokens. A token discarded later by ranked analysis stays on the existing title-search path. This preserves both indexed and cold-index behavior and matches Torznab.
