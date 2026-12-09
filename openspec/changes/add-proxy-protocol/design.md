# PROXY protocol on the HTTP listener

## Context

`client_addr::client_ip` is the one rule. The HTTP tracker
(`tracker/http.rs`) and the mesh upgrade (`mesh.rs`) both pass the
TCP peer from `ConnectInfo<SocketAddr>` plus the joined
`X-Forwarded-For`. Axum learns that peer from the listener address
(`axum::serve` + `into_make_service_with_connect_info`), before the
connection is read. The UDP tracker never calls this rule.

The Mjolnir gateway will write one PROXY header at the start of each
backend connection (v2 preferred, v1 possible) and then copy bytes.
`X-Forwarded-For` from that gateway is spoofable on the second
request of a keep-alive connection.

## Uniform order

Every TCP connection the HTTP listener accepts takes these steps.
`/announce`, `/scrape`, `/mesh/v1`, and every other route share them.
There is no second order for the upgrade.

1. Accept the TCP connection. This step returns as soon as the socket
   is accepted. A later header read runs on that connection alone.
2. Fold the peer address. If `--proxy-protocol` is off, or the trusted
   list is empty, or the peer is outside every trusted CIDR, hand the
   untouched stream to HTTP with `proxy_header = false`.
3. Otherwise read one header with a single 5 second timeout. v1 is a
   line of at most 107 bytes ending in CRLF. v2 is the 16-byte prefix
   plus the declared length, and a declared length above 2048 is
   refused without reading that body. A timeout, early close, or
   malformed header drops the socket. No HTTP response is written.
   Each drop increments a counter. At most one warning is written per
   second, and the warning carries the count, not a claimed address
   and not the header bytes.
4. A TCP source (v1 `TCP4` / `TCP6`, v2 command PROXY and family
   TCP-over-IPv4 `0x11` or TCP-over-IPv6 `0x21`) is folded and stored
   as the connection address with `proxy_header = true`. Bytes after
   the family address (v2 TLVs) are skipped. The remainder of the
   stream is HTTP.
5. No-address forms also set `proxy_header = true` and keep the socket
   address: v1 `UNKNOWN` (optional trailer ignored), v2 command LOCAL
   (any family, address block skipped), v2 command PROXY with family
   UNSPEC `0x00`. v2 command PROXY with UDP or UNIX is malformed and
   takes step 3's drop.

What stays true:

| Path | Header consumed | Client address | `X-Forwarded-For` |
| --- | --- | --- | --- |
| flag off | no | today's walk | today's walk |
| flag on, peer not trusted | no | socket, because the peer is not trusted | ignored |
| flag on, trusted, TCP source | yes | folded PROXY source IP | ignored, even if that IP is inside a trusted CIDR |
| flag on, trusted, no address | yes | folded socket IP | ignored |
| flag on, trusted, bad header | connection dropped | not served | not served |

The tracker's stored port stays the announced `port`. The PROXY source
port is not the listen port. UDP never reads a header.

`X-Forwarded-For` remains the path for a proxy that writes it on every
request. It is not the path for the Mjolnir gateway.

## Shape

No new crate. A hand-written parser lives in
`crates/index-server/src/proxy_protocol.rs`. It does not use types from
axum or hyper.

`client_addr::ObservedPeer` is `{ socket: SocketAddr, proxy_header: bool }`.
`observed_client(peer, forwarded, trusted)` returns `fold(socket.ip())`
when `proxy_header` is set, and otherwise calls `client_ip`. Announce
and the mesh upgrade call `observed_client`. Scrape keeps a connect-info
extractor and still does not use the address.

The listener always yields `ObservedPeer`, so the handlers have one
type.

- Flag off: a thin `Listener` whose `accept` is the tokio accept plus
  `proxy_header: false`. No bytes are read. This is today's path.
- Flag on: a background accept loop. A peer that does not need a header
  is queued at once. A trusted peer's header read is its own task with
  the 5 second timeout, then the task queues `(stream, ObservedPeer)`
  or drops the socket. `axum::serve` accepts from that queue, so one
  stalled peer cannot hold the accept loop. The header read uses
  `peek` / `try_read` and consumes only the header bytes, so hyper sees
  the HTTP that follows. Shutdown watches the same stop flag as the
  rest of `start`.

`--proxy-protocol` is a clap flag on `ClientAddrArgs`, default false,
next to `--trusted-proxy`. `Config` stores the bool (default false) so
tests can set it without the CLI. The flag is not added to the systemd
unit. If it is on and the trusted list is empty, the process still
starts, logs one warning, and serves every connection as today, because
no peer is trusted.

Refusals go through a small gate, `note_refusal(window, now_ms) ->
Option<count>`, so the once-per-second rule is a pure test. The log
line is the count only.

## Parser

v1 fields are split on ASCII space. `TCP4` is six fields, both
addresses IPv4, both ports `0..=65535`. `TCP6` is the same with IPv6.
`UNKNOWN` is `PROXY UNKNOWN` plus an optional trailer. Anything else,
a missing CRLF inside 107 bytes, or a line that would exceed 107, is
malformed.

v2 signature is the 12 bytes `\r\n\r\n\0\r\nQUIT\n`. The next byte is
version `0x2` in the high nibble and command LOCAL `0x0` or PROXY `0x1`
in the low nibble. The address length is a big-endian `u16`. TCP-over-IPv4
needs at least 12 address bytes and TCP-over-IPv6 at least 36; a shorter
block is malformed. Extra bytes are TLVs and are not parsed. The source
address is the first 4 or 16 bytes. It is folded the same way as a
socket address, so `::ffff:203.0.113.8` becomes `203.0.113.8`.

## Tests

Unit tests cover the parser (both versions, UNKNOWN, LOCAL, UNSPEC,
TLV tail, oversize length, bad family, bad v1 line) and the refusal
gate (many calls in one second, one log decision, a later second logs
again). Integration tests on a real listener cover: flag off ignores a
prefix; untrusted peer serves ordinary HTTP and does not honour a
prefix; trusted peer with HTTP-first, a too-long v1 line, or a v2
length of 2049 gets no response and stores no peer; v1 and v2 sources
are the stored announce address and a second request's
`X-Forwarded-For` does not replace them; UNKNOWN and LOCAL ignore
`X-Forwarded-For`; two PROXY sources do not share a membership bucket;
a stalled trusted connection does not delay a second connection's
announce; `GET /mesh/v1` upgrades after a header and the per-IP cap
uses the PROXY source.

## Rollout

Documented in `deploy/catalog/README.md` only. The server ships with
the flag off. The gateway ships with its option off. Operators turn
both on together. Until then the unit does not set `--trusted-proxy`
for this gateway, because `X-Forwarded-For` would be spoofable on the
second request.
