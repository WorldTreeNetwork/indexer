1. Pin chunk identity to the landed ChunkId and verify exact length, BEP 52 root and SHA-1 before any storage or announcement.
2. Pin signed-manifest identity to the entire signed envelope and keep trusted-key verification separate from transport delivery.
3. Require shared segment availability to survive manifest changes without tying a session to one manifest id.
4. Refuse availability updates that can resurrect evicted chunks through stale snapshots or reordered deltas.
5. Require request identity and bounded replay protection so delayed traffic cannot corrupt a different request.
6. Require independently safe receive/send limits from the first message, including asymmetric or lost Hello delivery.
7. Refuse peer-controlled allocations without admission limits, especially fragment maps, manifests and queued output.
8. Pin urgent fallback to elapsed demand time so trickling peers cannot indefinitely postpone HTTP recovery.
9. Require per-session polling and explicit transport handoff accounting that work with both messages and framed streams.
10. Trade some retransmission and snapshot overhead for bounded deterministic state that runs identically on native and wasm.
