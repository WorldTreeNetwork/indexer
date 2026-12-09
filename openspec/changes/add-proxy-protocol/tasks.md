# Tasks

- [ ] Hand-written PROXY v1 and v2 parser. No new crate. Caps: v1 107 bytes, v2 declared length at most 2048, one 5 second timeout for the header. TLVs skipped. UDP and UNIX PROXY families refused. UNKNOWN, LOCAL, and UNSPEC are no-address.
- [ ] `--proxy-protocol` on `ClientAddrArgs` and `Config`, default off. Off uses today's accept path and today's `client_ip` walk. On reads a header only for a trusted peer, on that connection's task, and closes a bad header without an HTTP response.
- [ ] `ObservedPeer` plus `observed_client`. Announce and the mesh upgrade use it. An accepted header ignores `X-Forwarded-For` for the whole connection, including a second request and a source that sits inside a trusted CIDR.
- [ ] Refusal counter and a pure once-per-second gate. The warning has no claimed address and no header bytes.
- [ ] Tests named in `design.md`: parser, refusal gate, listener paths, keep-alive, membership split, stalled peer, `/mesh/v1` upgrade.
- [ ] `deploy/catalog/README.md`: `X-Forwarded-For` is safe only behind a proxy that sets it on every request; the Mjolnir gateway uses `--proxy-protocol`; rollout is server off, gateway off, then both flip together. Do not edit `deploy/catalog/vm/catalog.service` or `gateway-catalog.toml`.

Out of scope, for the folder:

- Update the `serve-tracker` purpose sentence so it is not only `X-Forwarded-For`.
- Do not fold this change in the proxy lane.
