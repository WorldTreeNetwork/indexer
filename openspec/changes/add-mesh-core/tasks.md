# Tasks

- [ ] Crate `crates/mesh-core` depending on `index-format`; no threads/timers/sockets/randomness in the core
- [ ] Wire codec: ten v1 messages, shortest-form varints, size limits, malformed-input rejection
- [ ] Manifest registry: verify with trusted key, segment digests, root → (digest, index) locations
- [ ] Local have-set by chunk id; have-map messages (bitmap or index list, paged under the message limit)
- [ ] Sessions: open/close, Hello negotiation, remote have-maps, protocol errors close the session
- [ ] Download: fragment reassembly (out of order, duplicates), verification, store insert, corruption strikes and ban
- [ ] Upload: request queue, round-robin weighted by reciprocity, concurrency cap, optional rate limit, lazy fragmenting in `poll_transmit`
- [ ] Scheduler: urgent/background, rarest-first, peer choice, in-flight caps, timeouts, cancel, re-request, `Unavailable`
- [ ] Accounting: per-session and total up/down/verified/wasted bytes
- [ ] Manifest exchange: request, fragmented data, size cap, `ManifestReceived`
- [ ] Tests: codec round-trip and malformed input; two in-memory peers sync a segment; corrupted chunk rejected and re-fetched; reorder/duplicate/loss tolerance; peers on different manifest versions; scheduling and timeouts; accounting; manifest exchange
- [ ] Same suite on wasm32-unknown-unknown via wasm-bindgen-test (Node); `scripts/test-wasm.sh`
- [ ] Architecture review accept from an other-family reader (protocol blast)
