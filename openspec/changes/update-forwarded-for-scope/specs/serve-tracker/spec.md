## MODIFIED Requirements

### Requirement: Forwarded-for is opt-in and addresses stay in the swarm
<!-- base: ade391792e73da5e2cf26604e3c695ff8842a629 openspec/specs/serve-tracker/spec.md -->
The client address SHALL be the socket address unless
`--trusted-proxy` names at least one CIDR. The flag SHALL be
repeatable. Each value SHALL be `<ip>/<prefix>`. A value that is not
a CIDR SHALL refuse to start. An empty list, the default, SHALL
ignore `X-Forwarded-For` on every surface this rule feeds.

`--proxy-protocol` SHALL be off by default. With it off, the server
SHALL NOT read a PROXY protocol header. `--forwarded-for-scope` SHALL
be `request` or `connection`. The default SHALL be `request`. Omitting
the flag SHALL be `request`. A value that is neither SHALL refuse to
start. UDP SHALL NOT read the flag; a UDP announce keeps the socket
address.

`request` SHALL run the walk below on every request. That is today's
behaviour. It is the scope for a proxy that sets `X-Forwarded-For` on
every request and may reuse one upstream connection for different
clients. It is not safe behind the Mjolnir gateway, which replaces
`X-Forwarded-For` with the connection's peer address on the first
request of a connection and then copies later requests raw, so a later
request can supply its own header.

`connection` SHALL resolve the client address once, from the first
request the server parses on that connection, whatever the route, and
SHALL reuse that address for every later request on the connection.
`X-Forwarded-For` on a later request SHALL be ignored. The address
taken from the first request SHALL be the result of the walk below, so
a first request with no usable header latches the socket address. A
missing header, an unparseable token, and a header whose every
parseable address is trusted are not usable and latch the socket
address. The latch SHALL be taken for a request the server parsed even
when that request is not an announce, stores no peer, or is answered
with an error. Two requests on one connection SHALL resolve to one
address, so they SHALL share that address's membership bucket and that
address's mesh per-IP identity. A later header SHALL NOT mint a second
bucket or a second mesh identity on that connection.

That first request is one the proxy stamped only when the proxy and
this server agree on where the head ends. The Mjolnir gateway at
`7748f64d` finds the head at the first `\r\n\r\n` and copies any other
byte through, including a bare LF. This server, like `httparse`, ends
a head on `\n\n` as well. Under `connection`, when the TCP peer is
inside a trusted CIDR and no PROXY header was accepted, the server
SHALL read the first head itself, up to the first `\r\n\r\n`, before
it serves the connection. A `\n` not preceded by `\r`, or a `\r` not
followed by `\n`, in that head SHALL close the connection with no HTTP
response and SHALL NOT store a peer. A head of 8192 bytes with no
`\r\n\r\n`, or no terminator within 5 seconds, SHALL close the same
way. The read SHALL run on that connection's task and SHALL NOT stall
acceptance of other connections. A head whose every line ending is
CRLF SHALL be served, and the latch SHALL be the walk of that head.
`request` SHALL NOT do this read. The production unit SHALL NOT gain
`--trusted-proxy` except in the same change that enforces this close.

`connection` is unsafe when one server connection can carry two
clients. A proxy that rewrites every request and reuses an upstream
connection, including an HTTP/2 proxy that multiplexes clients, SHALL
stay on `request`. When the server accepts HTTP/2, concurrent streams
on one connection SHALL latch whichever request is resolved first, and
the others SHALL reuse that address. The Mjolnir gateway speaks
HTTP/1.1 to this server and maps one client connection to one backend
connection, which is the proxy `connection` is for.

`--forwarded-for-scope connection` with an empty trusted list SHALL
still start, SHALL log one warning, and SHALL behave as today: nothing
is trusted, so every request uses the socket address.

When `--proxy-protocol` is off and the trusted list is non-empty, the
server SHALL take a client address from `X-Forwarded-For` only when
the TCP peer address is inside one of those CIDRs. It SHALL walk the
header from the right and take the first address that is not itself
inside a trusted CIDR. A token that does not parse as an address,
including an empty token, SHALL end the walk, and the socket address
SHALL be used. The walk SHALL NOT skip that token. A missing header,
or a header whose every parseable address is trusted, SHALL fall back
to the socket address. The header SHALL NOT be read when the TCP peer
is outside every trusted CIDR. IPv4-mapped IPv6 addresses SHALL be
folded to IPv4 before the CIDR check and before the address is used.
Multiple `X-Forwarded-For` fields SHALL be read in order as one list.
Under `request`, that walk runs for the request being served. Under
`connection`, that walk runs only for the first parsed request on the
connection, and later requests use the latched result.

When `--proxy-protocol` is on, the HTTP listener SHALL apply one order
to every connection, before any route including `/announce`, `/scrape`,
and the `/mesh/v1` upgrade. The header read SHALL run on that
connection's task and SHALL NOT stall acceptance of other connections.

1. Accept the TCP connection.
2. If the trusted list is empty, or the TCP peer address (folded) is
   outside every trusted CIDR, leave the bytes untouched and serve
   HTTP as today. A leading PROXY header SHALL NOT be honoured. Those
   bytes are the HTTP request.
3. Otherwise read one PROXY protocol header, version 1 or version 2,
   with a timeout of 5 seconds. Version 1 SHALL be at most 107 bytes
   including the trailing CRLF. Version 2 SHALL be the 16-byte prefix
   plus the declared address length, and that length SHALL be refused
   when it is greater than 2048, without reading the declared body.
   Version 2 TLVs SHALL be skipped and SHALL NOT be interpreted. A
   timeout, an early close, or a malformed header SHALL close the
   connection without serving it. The server SHALL count each such
   refusal and SHALL write at most one log line per second for them.
   That line SHALL NOT contain the address claimed in the header and
   SHALL NOT contain the header bytes.
4. A valid header with a TCP source address (version 1 `TCP4` or
   `TCP6`, version 2 command PROXY with family TCP-over-IPv4 or
   TCP-over-IPv6) SHALL make that source IP, folded, the client
   address of every request on the connection. `X-Forwarded-For`
   SHALL be ignored on that connection, including when the source
   address is itself inside a trusted CIDR, and including a later
   request on the same connection.
5. Version 1 `UNKNOWN`, version 2 command LOCAL, and version 2 command
   PROXY with family UNSPEC SHALL mean no address. The client address
   SHALL be the socket address, and `X-Forwarded-For` SHALL be ignored
   on that connection.
6. A version 2 PROXY command whose family is UDP or UNIX SHALL be
   malformed and SHALL close the connection.

After that accept path, one order decides the client address of every
parsed request, on every route:

1. An accepted PROXY header (a TCP source, or a no-address header)
   wins. That address is the client for every request on the
   connection. `X-Forwarded-For` is ignored. `--forwarded-for-scope`
   does not apply.
2. Otherwise, when the trusted list is empty or the TCP peer is
   outside every trusted CIDR, the client address is the socket
   address. `X-Forwarded-For` is ignored. The scope does not change
   the result.
3. Otherwise the peer is trusted and no PROXY address was accepted.
   Under `connection`, a first head that is not all CRLF closes the
   connection and stores nothing. A CRLF head is served. `request`
   runs the walk on this request. `connection` runs the walk on the
   first parsed CRLF request and reuses it afterwards.

What stays true on each path:

| Path | Header consumed | Client address | `X-Forwarded-For` |
| --- | --- | --- | --- |
| `--proxy-protocol` off, scope `request` | no | the walk on this request, or the socket | the walk on this request |
| `--proxy-protocol` off, scope `connection`, first head not all CRLF | no | connection closed | not served |
| `--proxy-protocol` off, scope `connection`, no latch yet | no | the walk on this request, then latched | the walk on this request |
| `--proxy-protocol` off, scope `connection`, latched | no | the latched address | ignored |
| on, peer not trusted | no | the socket | ignored, because the peer is not trusted |
| on, trusted, TCP source | yes | the PROXY source IP | ignored |
| on, trusted, no address | yes | the socket | ignored |
| on, trusted, malformed | connection closed | not served | not served |

That one address SHALL be the HTTP tracker peer address, the
membership source, and the mesh observed source IP. The tracker's
listen port SHALL remain the announced `port`, not the PROXY source
port. UDP SHALL keep the socket address and SHALL NOT read a PROXY
header or `X-Forwarded-For`. The tracker SHALL NOT write peer
addresses to logs at any level, and SHALL NOT return them except in
the peer list of an announce for the same swarm. With
`--proxy-protocol` on and no trusted CIDR, the server SHALL still
start, and every connection SHALL be served as today.

#### Scenario: the header is ignored by default
- GIVEN no trusted proxy is configured
- WHEN an announce carries `X-Forwarded-For` set to another address
- THEN the stored peer address is the socket address

#### Scenario: an untrusted socket cannot supply the header
- GIVEN a trusted proxy CIDR that does not contain the TCP peer
- WHEN an announce carries `X-Forwarded-For` set to another address
- THEN the stored peer address is the socket address

#### Scenario: the rightmost untrusted address is the client
- GIVEN `--proxy-protocol` is off and the TCP peer is inside a trusted proxy CIDR
- WHEN an announce carries `X-Forwarded-For: 203.0.113.9, 198.51.100.1` and `198.51.100.1` is inside a trusted CIDR and `203.0.113.9` is not
- THEN the stored peer address is `203.0.113.9` and the listen port from the request

#### Scenario: a missing header keeps the socket
- GIVEN `--proxy-protocol` is off and the TCP peer is inside a trusted proxy CIDR
- WHEN an announce carries no `X-Forwarded-For` header
- THEN the stored peer address is the socket address

#### Scenario: an unparseable token stops the walk
- GIVEN `--proxy-protocol` is off and the TCP peer is inside a trusted proxy CIDR
- WHEN an announce carries `X-Forwarded-For: 203.0.113.66, not-an-address`
- THEN the stored peer address is the socket address

#### Scenario: the flag without a trusted CIDR changes nothing
- GIVEN `--proxy-protocol` is on and no trusted proxy is configured
- WHEN a client announces with no PROXY header
- THEN the server answers and the stored peer address is the socket address

#### Scenario: an untrusted peer keeps today's announce
- GIVEN `--proxy-protocol` is on and the TCP peer is outside every trusted CIDR
- WHEN an announce carries `X-Forwarded-For` set to another address and the connection does not begin with a PROXY header
- THEN the stored peer address is the socket address

#### Scenario: an untrusted PROXY prefix stores nothing from the header
- GIVEN `--proxy-protocol` is on and the TCP peer is outside every trusted CIDR
- WHEN the connection begins with a valid PROXY header naming `203.0.113.9`
- THEN no peer is stored at `203.0.113.9`

#### Scenario: a version 1 source is the peer for the whole connection
- GIVEN `--proxy-protocol` is on and the TCP peer is inside a trusted CIDR
- WHEN a connection begins with `PROXY TCP4 203.0.113.9 192.0.2.1 51000 8097\r\n` and then sends two announces, the second carrying `X-Forwarded-For: 198.51.100.8`
- THEN both announces store the peer address `203.0.113.9` with the announced port
- AND neither stores `198.51.100.8`

#### Scenario: a version 2 source with a TLV is the peer
- GIVEN `--proxy-protocol` is on and the TCP peer is inside a trusted CIDR
- WHEN a connection begins with a version 2 PROXY header for TCP over IPv4 whose source is `203.0.113.40` and whose address block is longer than 12 bytes
- THEN the stored peer address is `203.0.113.40` and the listen port from the request

#### Scenario: a mapped PROXY source folds to IPv4
- GIVEN `--proxy-protocol` is on and the TCP peer is inside a trusted CIDR
- WHEN the header is version 1 `TCP6` with source `::ffff:203.0.113.8`
- THEN the stored peer address is `203.0.113.8`

#### Scenario: UNKNOWN and LOCAL keep the socket and ignore the header
- GIVEN `--proxy-protocol` is on and the TCP peer is inside a trusted CIDR
- WHEN the header is `PROXY UNKNOWN\r\n` or a version 2 LOCAL command, and the announce carries `X-Forwarded-For: 203.0.113.9`
- THEN the stored peer address is the socket address

#### Scenario: a malformed header stores no peer
- GIVEN `--proxy-protocol` is on and the TCP peer is inside a trusted CIDR
- WHEN the first bytes are an HTTP request, or a version 1 line with no CRLF in the first 107 bytes, or a version 2 header whose declared length is 2049
- THEN the connection is closed and the client receives no HTTP response
- AND no peer is stored

#### Scenario: refused headers do not flood the log
- GIVEN `--proxy-protocol` is on and the TCP peer is inside a trusted CIDR
- WHEN many connections send a malformed header in the same second
- THEN each connection is closed
- AND the server writes at most one log line that second
- AND that line does not contain a claimed client address

#### Scenario: two PROXY sources do not share a membership bucket
- GIVEN `--proxy-protocol` is on, the TCP peer is inside a trusted CIDR, and the per-source rate is lower than the global rate
- WHEN two announces come from that peer with two distinct PROXY source addresses, and one address then announces more unknown infohashes than its per-source rate
- THEN that address receives `retry later` for the excess
- AND the other address's first announce of a mirrored infohash is not `retry later`

#### Scenario: request scope reads each header on one connection
- GIVEN `--forwarded-for-scope` is unset or `request`, `--proxy-protocol` is off, and the TCP peer is inside a trusted CIDR
- WHEN one keep-alive connection sends two announces, the first with `X-Forwarded-For: 203.0.113.9` and the second with `X-Forwarded-For: 198.51.100.8`
- THEN the first stores `203.0.113.9` and the second stores `198.51.100.8`

#### Scenario: connection scope reuses the first address
- GIVEN `--forwarded-for-scope connection`, `--proxy-protocol` is off, and the TCP peer is inside a trusted CIDR
- WHEN one keep-alive connection sends two announces, the first with `X-Forwarded-For: 203.0.113.9` and the second with `X-Forwarded-For: 198.51.100.8`
- THEN both store the peer address `203.0.113.9`
- AND neither stores `198.51.100.8`
- AND both announces share `203.0.113.9`'s membership bucket

#### Scenario: a missing first header latches the socket
- GIVEN `--forwarded-for-scope connection`, `--proxy-protocol` is off, and the TCP peer is inside a trusted CIDR
- WHEN the first request on a connection carries no `X-Forwarded-For`, and a later announce on that connection carries `X-Forwarded-For: 203.0.113.9`
- THEN the stored peer address is the socket address

#### Scenario: the latch is the first parsed request
- GIVEN `--forwarded-for-scope connection`, `--proxy-protocol` is off, and the TCP peer is inside a trusted CIDR
- WHEN the first request on a connection is not an announce, stores no peer, and carries `X-Forwarded-For: 203.0.113.9`, and a later announce on that connection carries `X-Forwarded-For: 198.51.100.8`
- THEN the stored peer address is `203.0.113.9`

#### Scenario: a later header does not change the mesh identity
- GIVEN `--forwarded-for-scope connection`, `--proxy-protocol` is off, the TCP peer is inside a trusted CIDR, and `--mesh-per-ip` is 1
- WHEN one connection's first request carries `X-Forwarded-For: 203.0.113.9` and a later mesh upgrade on that connection carries `X-Forwarded-For: 198.51.100.8`
- THEN the connection counts as `203.0.113.9`
- AND a second connection whose first request resolves to `203.0.113.9` is refused by the per-IP cap
- AND a connection whose first request resolves to `198.51.100.8` is accepted

#### Scenario: connection scope with no trusted CIDR changes nothing
- GIVEN `--forwarded-for-scope connection` and no trusted proxy is configured
- WHEN the process starts and an announce carries `X-Forwarded-For` set to another address
- THEN the process is running and the stored peer address is the socket address

#### Scenario: a first head the proxy did not stamp stores nothing
- GIVEN `--forwarded-for-scope connection`, `--proxy-protocol` is off, and the TCP peer is inside a trusted CIDR
- WHEN the first bytes are `GET /announce?info_hash=aa&peer_id=bb&port=1111 HTTP/1.1\r\nHost: x\r\nX-Pad: a\nX-Forwarded-For: 203.0.113.66\n\nGET /nope HTTP/1.1\r\nHost: x\r\nX-Forwarded-For: 45.76.77.97\r\n\r\n`
- THEN the connection is closed and the client receives no HTTP response
- AND no peer is stored at `203.0.113.66` or at `45.76.77.97`
