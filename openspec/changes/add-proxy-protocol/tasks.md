# Tasks

- [ ] Hand-written PROXY v1 and v2 parser. No new crate. Caps: v1 107 bytes, v2 declared length at most 2048, one 5 second timeout for the header. TLVs skipped. UDP and UNIX PROXY families refused. UNKNOWN, LOCAL, and UNSPEC are no-address.
- [ ] `--proxy-protocol` on `ClientAddrArgs` and `Config`, default off. Off uses today's accept path and today's `client_ip` walk. On reads a header only for a trusted peer, on that connection's task, and closes a bad header without an HTTP response.
- [ ] `ObservedPeer` plus `observed_client`. Announce and the mesh upgrade use it. An accepted header ignores `X-Forwarded-For` for the whole connection, including a second request and a source that sits inside a trusted CIDR.
- [ ] Refusal counter and a pure once-per-second gate. The warning has no claimed address and no header bytes.
- [ ] Tests named in `design.md`: parser, refusal gate, listener paths, keep-alive, membership split, stalled peer, `/mesh/v1` upgrade.
- [ ] `deploy/catalog/README.md`: `X-Forwarded-For` is safe only behind a proxy that sets it on every request; the Mjolnir gateway uses `--proxy-protocol`; rollout is server off, gateway off, then both flip together. The same unit edit also sets `--mesh-per-ip` down from 4096 to a per-client value (default 32 unless the operator picks another), because the cap then counts the PROXY source. A client on the gateway's own address, such as `curl` from the host to the guest, gets no HTTP response once the flag is on. Do not edit `deploy/catalog/vm/catalog.service` or `gateway-catalog.toml`.

Out of scope, for the folder:

- Update the `serve-tracker` purpose sentence so it is not only `X-Forwarded-For`.
- Do not fold this change in the proxy lane.

Owed from advise 2026-12-08 (`reviews/2026-12-08-advise.md`):

- [x] Design "Shape" and the `serve-http` delta: pin the accept path's failure behaviour. A connection-level accept error continues; any other accept error logs and retries after 1 second, as `axum::serve` does today. The flag-on accept loop is a supervised task: if it or its queue ends other than by shutdown, the HTTP task returns an error and the process exits. The queue is bounded and a full queue pauses accepting. The flag-off wrapper delegates to axum's `TcpListener` listener. Add a test that the serve task ends with an error when the accept side ends.
- [x] Design "Rollout" and the `deploy/catalog/README.md` task: the joint flip also lowers `--mesh-per-ip` on the unit from 4096 to a per-client value, because the cap then counts the PROXY source and 4096 equals the whole mesh. Still do not edit the unit in this change.
