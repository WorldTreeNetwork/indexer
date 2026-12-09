# update-forwarded-for-scope

> **ACTIVE BUILD**

**Rigor:** architecture

Bead: `indexer-xw2`. Authority: the human granted this whole intention
to the latch builder (orchestrator brief, 2026-12-09). Bounds: one
opt-in flag, default `request`; `connection` latches the first parsed
request from a trusted proxy; an accepted PROXY address still wins; an
empty trusted list warns once and behaves as today; edit
`deploy/catalog/vm/catalog.service` and `deploy/catalog/README.md`; do
not deploy, fold, or push; keep `--tracker-udp 127.0.0.1:6969`.

## Why

The Mjolnir gateway (commit `7748f64d`, live since 2026-12-09 09:58 UTC)
replaces `X-Forwarded-For` with the connection's peer address on the
first request of each client connection and then copies later
keep-alive requests raw. `--trusted-proxy` as built (`8092204`) reads
the header on every request, so the second request on that connection
can name any client address. That forges a tracker peer and steps
around the per-source membership limit and the mesh per-IP cap. The
gateway does not send PROXY protocol, so `--proxy-protocol` stays off.

## What

- `--forwarded-for-scope <request|connection>`, default `request`.
  `request` is today's walk, on every request. `connection` resolves
  once, from the first request the server parses on that connection,
  whatever the route, and reuses it. A later `X-Forwarded-For` is
  ignored. No usable header on the first request latches the socket
  address.
- An accepted PROXY header still wins over the scope and over
  `X-Forwarded-For`.
- Under `connection`, a trusted peer's first head is served only when
  every line ending is CRLF. A bare LF or bare CR, the framing the
  gateway does not treat as a head boundary, closes the connection and
  stores no peer. The VM unit gains `--trusted-proxy` only together
  with that close.
- `connection` with an empty `--trusted-proxy` list starts, logs one
  warning, and serves every connection as today.
- That one address remains the HTTP tracker peer, the membership
  source, and the mesh observed source. UDP stays on the socket.
- `deploy/catalog/vm/catalog.service` gains
  `--trusted-proxy 45.76.77.97/32 --forwarded-for-scope connection`
  and drops `--mesh-per-ip 4096` so the cap returns to its default of
  32. `--tracker-udp 127.0.0.1:6969` stays. The README explains the
  scope and why this gateway uses `connection`.

## Impact

- Capabilities: MODIFIED `serve-tracker` (requirement "Forwarded-for is
  opt-in and addresses stay in the swarm"). `serve-http` and
  `mesh-transport` stay as they are: both already take this rule's
  client address, and their scenarios are about distinct connections
  or an accepted PROXY header.
- ADRs: none

## User journey & surfaces

The operator, from the existing `serve` flags and
`deploy/catalog/vm/catalog.service`. Working: a keep-alive connection
from `45.76.77.97` is one client, the address on its first request, for
the tracker peer, the membership bucket, and the mesh per-IP cap.
Empty trusted list: the process starts, logs one warning, and keeps
the socket address. A value other than `request` or `connection`
refuses to start. Off, the default: each request walks its own header,
which is what nginx and Caddy need.

No new UI because the catalogue site does not choose the client
address. Clients already reach this through announce and mesh.

## Out of scope

- Deploying the unit. The orchestrator deploys.
- `deploy/catalog/catalog.service` (the non-VM unit). It keeps
  `--mesh-per-ip 4096`.
- Turning on `--proxy-protocol`. The gateway does not send it.
- UDP announces, and the `ip` / `ipv4` / `ipv6` query parameters.
- Editing the Mjolnir gateway.
