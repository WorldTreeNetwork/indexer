# add-proxy-protocol

> **ACTIVE BUILD**

**Rigor:** architecture

Bead: `indexer-8wj`. Authority: the human granted this whole intention.
Bounds on the bead and the lane brief: the production unit stays off
until the Mjolnir gateway ships the matching option, then both flip
together. This change does not edit `deploy/catalog/vm/catalog.service`
or `gateway-catalog.toml`, does not edit the Mjolnir repo, and does not
fold, push, or deploy.

## Why

`--trusted-proxy` plus `X-Forwarded-For` (8092204) is not safe behind the
Mjolnir gateway. That gateway rewrites only the first header block of a
client connection and then copies bytes raw, so on a keep-alive
connection the second request can carry the client's own
`X-Forwarded-For` and the server would trust it. The gateway will send
a PROXY protocol header once per backend connection instead. The HTTP
listener has to accept that header, and only from a peer already inside
a trusted CIDR.

## What

- Capabilities: `serve-http`, `serve-tracker`, `mesh-transport`.
- New opt-in `--proxy-protocol`, off by default. Off means today's
  bytes and today's client-address rule, including `X-Forwarded-For`
  for a proxy that sets the header on every request.
- On, and the TCP peer is outside every `--trusted-proxy` CIDR: the
  stream is HTTP, as today. A leading PROXY header is a bad request
  and is never a client address.
- On, and the TCP peer is inside a trusted CIDR: the connection must
  begin with one valid PROXY v1 or v2 header. Anything else closes
  the connection with no HTTP response. The read is bounded (5
  seconds, v1 at most 107 bytes, v2 address length at most 2048) and
  does not stall acceptance of other connections.
- A TCP source address in that header is the client address for every
  request on the connection. `X-Forwarded-For` is ignored on that
  connection. v1 `UNKNOWN`, v2 `LOCAL`, and v2 PROXY with family
  UNSPEC mean no address: the socket address is used, and
  `X-Forwarded-For` is still ignored. That is how a proxy health
  probe looks.
- That address is the same one rule as today: HTTP tracker peer,
  membership source, mesh observed source. UDP is unchanged.
- `X-Forwarded-For` stays for nginx and Caddy. The spec and
  `deploy/catalog/README.md` say it is safe only behind a proxy that
  sets it on every request, and that the Mjolnir gateway uses
  `--proxy-protocol`.

## Impact

- Capabilities: MODIFIED `serve-tracker`, `serve-http`, `mesh-transport`.
- ADRs: none. `ARCHITECTURE.md` does not change shape; the listener
  grows a prefix read in front of the existing HTTP server.

## User journey & surfaces

No new UI because the outcome is the client address already stored by
the HTTP tracker, the membership buckets, and the mesh per-IP cap.
An operator turns the flag on only together with the gateway. A
catalogue browser does not see a new page.

Working: a trusted peer sends a v1 or v2 header, then ordinary HTTP,
including `GET /mesh/v1`. The stored address is the header's source.
Empty: the flag is off, or no trusted CIDR is set, and every
connection is served as today. Failed: a trusted peer sends no header
or a bad one and the connection closes with no response, counted and
logged at most once a second. Off: `--proxy-protocol` absent, which
is production until the joint flip.

## Out of scope

- Editing the Mjolnir gateway (bead `mjolnir-rx7v`, other repo).
- Setting `--proxy-protocol` or `--trusted-proxy` on
  `deploy/catalog/vm/catalog.service`, or editing `gateway-catalog.toml`.
- Removing `X-Forwarded-For`. It stays for proxies that rewrite every
  request.
- Interpreting v2 TLVs, trusting a PROXY header from an untrusted peer,
  or changing the UDP tracker.
- Folding this change. The folder updates the living specs later,
  including the `serve-tracker` purpose sentence that still says the
  address comes only from `X-Forwarded-For`.
