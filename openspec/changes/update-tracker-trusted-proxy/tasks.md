# Tasks

- [ ] `client_addr` module: CIDR parse (refuse a non-CIDR at start), the walk in design.md, and repeatable `--trusted-proxy` flattened into `ServeArgs` and stored on `TrackerConfig`. Remove `--tracker-trust-forwarded-for`.
- [ ] HTTP announce uses that address for the stored peer and the membership source. UDP stays on the socket. Default and untrusted-socket paths ignore the header.
- [ ] Mesh upgrade passes that address to the hub as the connection source, so the per-IP cap and the QUIC rewrite share it. Hub code stays as it is.
- [ ] Tests: unit tests for the walk (rightmost untrusted, skip junk, all-trusted and missing fall back, mapped fold, untrusted socket ignores the header); tracker tests updated off `trust_forwarded_for`, including a trusted proxy that splits membership buckets and a default that does not.
- [ ] `deploy/catalog/README.md` documents the flag, the walk, that the unit does not set it, and why `--tracker-udp 127.0.0.1:6969` stays. Do not edit the unit. Do not add an off switch for UDP.
