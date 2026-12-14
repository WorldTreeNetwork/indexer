# Index direction

## Decision 5 (orchestrator)

Refresh on catalogue and metadata changes. Coalesce changes during a build, finish a compatible build and schedule the newest target without restarting for every append. Bound rebuild frequency and require a configurable finite lag limit when enabled. Measure lag from a known divergence or conservative persisted bound, never reset it by restarting or rereading the same stale source. An unchanged current generation does not expire merely from age. Release verification measures whether the policy can keep up.

Require matching publisher and exact manifest identity at equal sequence. Older snapshots require verified history such as the segment checks in ranked/store.rs or a continuously verified chain. Reject unprovable history, rollback ahead of the target, and equal source generation with conflicting digest. Revalidate at publication. No startup reader without a validated head. Allow a pinned compatible reader during transient source failure only within the lag bound. Preserve title search and expose unavailability. Test rollups during construction and report starvation risk. Avoid endless rebuilds on a static target.

## Decision 6 (orchestrator)

Require a configured generation-byte refusal threshold. Document that it cannot guarantee peak disk. Keep format caps versioned and a separate prose indexing switch. Retain field and term evidence for explanations without stored description snippets. Validate payload-only publication before relying on it. Preserve unknown languages. Alias expansion belongs to the filter work.
