# Trusted-proxy client address

## Decision

DECISION 2 on `indexer-a16`: `--trusted-proxy <cidr>`, repeatable,
default none. The client address comes from `X-Forwarded-For` only when
the TCP peer is inside a trusted CIDR. Walk the header from the right
and take the first address that is not itself trusted. A missing or
unparsable header falls back to the socket address. PROXY protocol is
rejected.

One refinement, recorded here because the decision's "only when" does
not coexist with the old flag: `--tracker-trust-forwarded-for` is
removed. That flag stored the leftmost header address from any socket
and left membership on the socket. Production does not set it.

## One order

`client_ip(socket, forwarded-for, trusted) -> IpAddr` runs before the
tracker peer is stored, before the membership key is taken, and before
the mesh hub is told the connection's source. UDP does not call it.

1. Fold an IPv4-mapped IPv6 socket to IPv4. The tracker already does
   this. Mesh today keeps the mapped form; it will fold too, so the
   three surfaces name one address. With no trusted proxy this is the
   only mesh change, and only for a mapped socket.
2. If the trusted set is empty, or the folded socket is outside every
   trusted CIDR, return that socket address. Do not read the header.
3. Join every `X-Forwarded-For` field, in order, with a comma.
4. Walk the tokens from the right. Trim whitespace. A token parses when
   it is an IP, an IP inside one pair of brackets, `ipv4:port`, or
   `[ipv6]:port`. The port is not part of the address. Fold a mapped
   result to IPv4. A token that does not parse, including an empty
   token, ends the walk and the result is the socket address. Do not
   skip it and continue left. An address inside a trusted CIDR is
   passed over and the walk continues.
5. The first remaining untrusted address is the client. If the walk
   ends with only trusted addresses, or the header is missing, return
   the socket address.

A CIDR is `<ip>/<prefix>`. Host bits are masked. A bare IP, a prefix
past 32 or 128, or other junk refuses process start. `0.0.0.0/0` and
`::/0` are valid and trust every address of that family; the README
tells the operator not to set them. An IPv4 CIDR matches only IPv4,
after the mapped fold.

| Path | Peer stored / cap key | Header |
| --- | --- | --- |
| No `--trusted-proxy` | Socket address (folded) | Ignored |
| TCP peer outside every CIDR | Socket address (folded) | Ignored |
| Trusted peer, usable header | Rightmost untrusted address | Read |
| Trusted peer, missing, empty, or no usable address | Socket address (folded) | Read, then discarded |
| UDP announce | Socket address, as today | None |

What stays true on every path: the announced port is the peer port;
`ip`, `ipv4`, and `ipv6` are ignored; UDP ignores its IP field;
membership is still one IPv4 address or one IPv6 /64; the mesh cap is
still exact equality of the observed address, default 32; peer
addresses are not logged; scrape does not write a peer.

What changes only on the trusted-peer path: two HTTP clients on one
proxy socket with two resolved addresses are two tracker peers, two
membership keys (unless they share an IPv6 /64), and two mesh cap
keys. The QUIC rewrite of a private host address uses that same
observed address, so it points at the client instead of the proxy.

## Where it lives

- `crates/index-server/src/client_addr.rs`: the rule, the CIDR parser,
  and the one clap struct `--trusted-proxy`.
- `ServeArgs` flattens that struct. `to_config` stores the list on
  `TrackerConfig`. Mesh reads it from the tracker config already on
  `AppState`. No second copy.
- `tracker/http.rs` uses the result for the peer and for the membership
  source. `membership::socket_ip` remains the UDP path.
- `mesh.rs` `upgrade` passes the result into `Hub::connect`. The hub
  is unchanged. Its per-IP count and `rewrite_quic_addr` both keep
  that one `source`.

## Production

The gateway does not send `X-Forwarded-For`. The unit does not gain
`--trusted-proxy`. README documents the flag, the walk, and that the
guest's view of the gateway is the host side of the VM network (the
guest is `10.201.138.138`). The unit keeps
`--tracker-udp 127.0.0.1:6969` because the UDP listener cannot be
turned off.

## Threats

A client who is not a trusted peer cannot change its stored address by
sending the header. The header is not read unless the TCP peer is
trusted. When it is read, a token that does not parse ends the walk at
the socket address, so text the client wrote to the left of that token
is not stored. A client who can speak as a trusted peer can set the
address, which is the definition of the allowlist. The proxy must
append or set the real client. If it forwards a client-supplied header
unchanged, the rightmost untrusted address is whatever the client
wrote. That is the proxy's bug; this server cannot see it.

The old leftmost-from-anyone flag is the spoof this allowlist closes.
Keeping it as a second mode would leave that spoof one flag away.
