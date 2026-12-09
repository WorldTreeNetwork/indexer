# Tasks

- [x] `client_addr` module: CIDR parse (refuse a non-CIDR at start), the walk in design.md, and repeatable `--trusted-proxy` flattened into `ServeArgs` and stored on `TrackerConfig`. Remove `--tracker-trust-forwarded-for`.
- [x] HTTP announce uses that address for the stored peer and the membership source. UDP stays on the socket. Default and untrusted-socket paths ignore the header.
- [x] Mesh upgrade passes that address to the hub as the connection source, so the per-IP cap and the QUIC rewrite share it. Hub code stays as it is.
- [x] Tests: unit tests for the walk (rightmost untrusted, an unparseable token stops the walk and the socket address is used, all-trusted and missing fall back, mapped fold, untrusted socket ignores the header); tracker tests updated off `trust_forwarded_for`, including a trusted proxy that splits membership buckets and a default that does not.
- [x] `deploy/catalog/README.md` documents the flag, the walk, that the unit does not set it, and why `--tracker-udp 127.0.0.1:6969` stays. Do not edit the unit. Do not add an off switch for UDP.

## Owed from advise 2026-12-08 (send-back)

- [x] The walk stops at the first token that does not parse and uses the socket address. It does not skip that token. State this in the `serve-tracker` delta and in `design.md` step 4 in place of "SHALL be skipped", and correct the Threats sentence it protects. See `reviews/2026-12-08-advise.md`.
- [x] Add a `serve-tracker` scenario: trusted peer, header `203.0.113.66, <token that does not parse>`, stored peer is the socket address. Change the walk test above from "skip junk" to that stop.

