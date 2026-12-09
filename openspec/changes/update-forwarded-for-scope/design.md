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

## Threats this does not take

- A first request with no usable header pins the socket, which is the
  gateway address `45.76.77.97`, for the life of that connection. A
  later client-supplied header must not reopen it. The gateway stamps
  the first request; a connection it did not stamp stays the proxy.
- The latch is the first request this server parses, not "the first
  announce". A health check or a 404 on that connection wins. That is
  the decision.
- `request` remains the default so a proxy that rewrites every request
  is unchanged.
