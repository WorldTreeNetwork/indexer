# update-forwarded-for-scope

## Where the latch lives

`ConnectInfo<ObservedPeer>` is one value per TCP connection. Axum 0.8
builds it once, in `IntoMakeServiceWithConnectInfo::call`, and
`tower_http::add_extension` clones it onto each request. `ObservedPeer`
gains an `Arc<OnceLock<IpAddr>>` created when the connection is
accepted (`proxy_listen.rs` builds the peer; `Connected` clones it).
Cloning the peer shares the cell. A handler that mutated a `Copy`
peer would not be visible to the next request, so the cell has to be
shared.

`observed_client` keeps today's branches:

1. `proxy_header` is set: return the folded socket IP. Do not read
   `X-Forwarded-For` and do not fill the cell. An accepted PROXY
   address, including a no-address header, still wins.
2. Scope `request`: `client_ip` for this request. Do not fill the cell.
3. Scope `connection`: `get_or_init` the cell with `client_ip` for this
   request. A later call returns the stored address and ignores the
   header it was passed.

`client_ip` is unchanged. "No usable header" is already its socket
fallback, so the latch stores that result rather than a second walk.

## One order

The accept path in the living requirement is unchanged (steps 1–6 when
`--proxy-protocol` is on). After a request is parsed, every route uses
the three-step order in the delta: PROXY, else untrusted socket, else
the scope's walk. The same order is the mesh observed source and the
membership source, because both call `observed_client`.

The latch has to run for a route that never asks for a client address.
A layer on the outermost router, after `merge(mesh)`, calls
`observed_client` when the scope is `connection`. The last layer is
the first to see the request, and a layer above `merge(mesh)` would
miss `/mesh/v1`. Scope `request` installs no latch. A request hyper
never parses does not reach the layer and does not latch.

## HTTP/2

`OnceLock::get_or_init` is the race. If the server accepts HTTP/2,
whichever task resolves first stores the address. Stream id order is
not the rule. The gateway speaks HTTP/1.1 to this backend, so the
production path is one request at a time on the connection. A proxy
that multiplexes different clients on one connection, HTTP/1.1 or
HTTP/2, must leave the scope at `request`.

## Flag and warning

`--forwarded-for-scope` is a clap value enum on `ClientAddrArgs`,
default `request`, stored on `Config` and copied onto `AppState`. An
unknown value fails `parse` and the process does not start. In
`start`, `connection` with an empty trusted list logs one warning, the
same way `--proxy-protocol` with an empty list does, and then serves
as today because `client_ip` already ignores the header.

## Production unit

`deploy/catalog/vm/catalog.service` only. Add
`--trusted-proxy 45.76.77.97/32 --forwarded-for-scope connection` and
delete `--mesh-per-ip 4096`. The flag default is 32
(`mesh.rs`). `--tracker-udp 127.0.0.1:6969` stays.
`deploy/catalog/catalog.service` is not edited. Do not deploy.

## First head framing

Confirmed against gateway `7748f64d` (`set_or_replace_header` and
`read_until_headers`, unchanged by that commit except to stamp
`X-Forwarded-For` with the same helper). The gateway ends a head at
`\r\n\r\n` and splits lines on `\r\n` only. A client head

```
GET /announce?info_hash=aa&peer_id=bb&port=1111 HTTP/1.1\r\nHost: x\r\nX-Pad: a\nX-Forwarded-For: 203.0.113.66\n\nGET /nope HTTP/1.1\r\nHost: x\r\nX-Forwarded-For: 198.51.100.8\r\n\r\n
```

is one gateway head. After the proto and `X-Forwarded-For` rewrites the
backend is sent

```
GET /announce?info_hash=aa&peer_id=bb&port=1111 HTTP/1.1\r\nHost: x\r\nX-Pad: a\nX-Forwarded-For: 203.0.113.66\n\nGET /nope HTTP/1.1\r\nHost: x\r\nX-Forwarded-Proto: http\r\nX-Forwarded-For: 45.76.77.97\r\n\r\n
```

`httparse` ends a head on `\n\n` (`httparse` 1.10.1 `src/lib.rs`
around the bare-`\n` complete path). The first request this server
would parse carries `203.0.113.66`, and the stamp is on the second.
`connection` would latch the client's address. Keep-alive is not
required.

The close is on this server. The gateway repo is out of scope. Under
`connection`, a trusted peer, and no accepted PROXY header, the
listener reads the first head up to `\r\n\r\n` on that connection's
task. The 8192-byte cap counts the head only. Bytes read past the
terminator, including a body that arrived with the head, are replayed
to hyper. The gateway's own buffer is 8192 and then it adds the stamp,
so a client head near that cap can pass the gateway and be closed
here. That fails closed. A bare LF or a bare CR closes the connection
with no response and stores no peer. A first head that begins with
`\r\n` closes the same way: hyper would skip that empty line and parse
a later request this read did not check. A head of 8192 bytes with no
`\r\n\r\n`, or no terminator within 5 seconds, closes the same way.
Refusals are counted and logged at most once per second, with no
claimed address, the same window as a refused PROXY header. A CRLF
head that does not begin with `\r\n` is replayed to hyper, and the
latch is the walk of that head. `request` does not do this read. The
VM unit gains `--trusted-proxy` only in the same change as this close.

## Threats this does not take

- A first CRLF request with no usable header pins the socket, which is
  the gateway address `45.76.77.97`, for the life of that connection. A
  later client-supplied header must not reopen it. The gateway stamps
  the first request; a connection it did not stamp stays the proxy.
- The latch is the first request this server parses, not "the first
  announce". A health check or a 404 on that connection wins. That is
  the decision.
- `request` remains the default so a proxy that rewrites every request
  is unchanged. `request` does not claim the first head is the
  gateway's stamp, and it does not refuse a bare LF.
