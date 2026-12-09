# update-tracker-trusted-proxy

> **ACTIVE BUILD**

**Rigor:** architecture

Bead: `indexer-kjc`. Authority: campaign `indexer-a16` (human 2026-12-08:
orchestrate the open beads, then deploy). Bounds on the root bead: no
destructive action on the production host, no edit to the Mjolnir repo
or gateway. This node does not add `--trusted-proxy` to the unit.

## Why

Production HTTP announces are recorded as the Mjolnir gateway. Two
announces to `https://catalog.worldtree.network/announce` from
`23.93.161.1` came back as peer `45.76.77.97:51001`. The tracker keys
the peer on the socket address, and the membership buckets and the mesh
per-IP cap collapse to that one gateway address. The unit already sets
`--mesh-per-ip 4096` because of this.

## What

- One client-address rule, `--trusted-proxy <cidr>` (repeatable, default
  none). `X-Forwarded-For` is read only when the TCP peer is inside a
  trusted CIDR. The server walks that header from the right and takes
  the first address that is not itself trusted. A token that does not
  parse ends the walk and the socket address is used; the walk does not
  skip that token. A missing header, or a header whose every parseable
  address is trusted, also falls back to the socket address. With no
  trusted proxy configured, the header is ignored. That is the living scenario
  "the header is ignored by default".
- That one address is the HTTP tracker peer, the membership source
  (then IPv4, or IPv6 /64, as today), and the mesh observed source. The
  mesh per-IP cap and the QUIC private-address rewrite both use that
  observed source, because the hub stores one address per connection.
- UDP announces stay on the socket address. There is no forwarded header
  on UDP. PROXY protocol is not read.
- `--tracker-trust-forwarded-for` goes away. It trusted the leftmost
  address from any socket, including a client who is not a proxy.
  DECISION 2 allows the header only from a trusted peer. Nothing in
  `deploy/` sets the old flag.
- The catalog unit keeps `--tracker-udp 127.0.0.1:6969`. The flag
  defaults to `0.0.0.0:6969` and the UDP socket always binds, so
  omitting it would listen on every interface. No off switch is added.

## Impact

- Capabilities: serve-tracker MODIFIED (HTTP peer address, membership
  source, forwarded-for). mesh-transport MODIFIED (observed source for
  the per-IP cap and the QUIC rewrite).
- ADRs: none in this change. `ARCHITECTURE.md` still says the server
  does not read `X-Forwarded-For`. Fold amends that sentence. The
  purpose line of `serve-tracker` still says "opt-in forwarded-for";
  fold should say trusted-proxy there too. This change does not edit
  living specs.
- No new UI because the address is chosen on the existing announce and
  mesh-upgrade paths. The operator surface is the flag and
  `deploy/catalog/README.md`.

## User journey & surfaces

An HTTP announcer behind the gateway is stored as its own address once
an operator sets `--trusted-proxy` to the gateway's CIDR and the gateway
sends `X-Forwarded-For`. Until both are true, the stored peer is the
socket address, which is what production does today.

Working: a trusted peer, a header whose rightmost untrusted address is
the client. The peer list, the membership bucket, and the mesh cap use
that client.

Empty: no flag. The header is ignored on every surface.

Failed: the peer is not in a trusted CIDR, or the header is missing or
has no usable address. The socket address is used. A value that is not
a CIDR refuses to start.

Off: UDP, and every request when the list is empty.

## Out of scope

- Editing the Mjolnir gateway so it sends `X-Forwarded-For`. It sends
  only `X-Forwarded-Proto` today
  (`mjolnir/native/mjolnir_gateway/src/main.rs:1305`). This ships inert
  in production.
- Putting `--trusted-proxy` on `deploy/catalog/vm/catalog.service`. The
  guest sees the gateway from the host side of the VM network. The
  orchestrator chooses the CIDR when the gateway sends the header.
- A switch to disable the UDP tracker.
- `deploy/catalog/catalog.service` (the old host unit).
- Changing membership key shape (IPv4 address, IPv6 /64) or the mesh
  cap's exact-address compare.
- `ip` / `ipv4` / `ipv6` query parameters, and the `Forwarded` header.
