---
spike_id: iroh-vs-quic
hypothesis_id: null
source_synthesis: null
run_at: 2026-12-02
verdict: prefer-c-until-a-direct-path
version-pinned: iroh 1.5.0 (2026-11-19); iroh-relay 1.5.0; noq 1.5.0; quinn 0.11.12; rustc 1.95.0 (59807616e 2026-04-14)
---

# Spike: Iroh versus bare Quinn for native mesh peers

## Production update after the measurements (2026-12-02)

WorldTree Edge now serves both `edge.worldtree.network` and the original relay hostname. Iroh 1.0.0 and 1.5.0 clients verified public IPv4 address discovery on UDP 7842 and relay-only transfers over TCP 443 on both names. The production relay now caps each sender at 512 KiB/s with a 2 MiB burst. The throughput measurements below predate this cap. The two-independent-NAT direct-path test remains open as Mjolnir bead `mjolnir-kp7m`. [WorldTree Edge runbook](https://github.com/WorldTreeNetwork/mjolnir/blob/c4804d4bc7874956871c0c3ef225a9368a4cd709/docs/runbooks/iroh-relay.md)

## Question

Native peers today speak bare Quinn (`crates/mesh-transport/src/native/quic.rs`: one bidi stream, u32 length prefix, self-signed cert, SHA-256 DER pin from the signalling hub, ALPN `mesh/1`, idle 10 s, keepalive 2 s, 8 bidi / 0 uni). That path has no NAT traversal, so two peers behind home routers fall back to the HTTP seed. The human leans toward replacing Quinn with Iroh, because being found and routable matters more than latency, and wants the cost measured first.

Options: (a) replace Quinn with Iroh, (b) run Iroh beside Quinn, (c) stay on Quinn.

This file is a measurement. It is not a product change.

## How the numbers were taken

Scratch crate, not a workspace member, own `Cargo.lock`, at `/tmp/claude-1000/-home-dorje-work-WorldTree-indexer/8f76488d-1f75-4ad6-87e4-42e61cba5002/scratchpad/iroh-spike/`. Release binary `target/release/bench`. Nothing in this repository's `Cargo.lock` was changed.

Versions that linked, from `cargo tree` of that scratch project: `iroh` 1.5.0, `iroh-relay` 1.5.0, `noq` 1.5.0, `quinn` 0.11.12. Toolchain `rustc 1.95.0 (59807616e 2026-04-14)`. Workspace `rust-version` is 1.95 (`Cargo.toml`).

The locked endpoint, the one the relay numbers use, is `Endpoint::builder(presets::Minimal)`, `clear_address_lookup()`, `portmapper_config(Disabled)`, ALPN `mesh/1`, `SecretKey::generate()`, and `RelayMode::Custom` with `RelayConfig::new(url, None)`. `None` skips QUIC address discovery. `RelayMode::custom([url])` turns discovery on (default UDP 7842) and was not used for the published relay numbers. `NetReportConfig::minimal()` disables the HTTPS probe that selects the home relay; against this relay it left the endpoint offline, so the published runs leave the default net report on. DNS for the relay hostname is part of that configuration.

Setup: n = 32. Median is the mean of the two middle samples. p95 is the sorted sample at index `ceil(0.95 * n) - 1` (index 30 of 32). Quinn's clock starts after certificate generation. Iroh's cold clock starts at `bind()`. Throughput is one bidi stream, 256 MiB of payload each direction, one run each. Wall goodput is `256 MiB / wall_ms`.

Loopback and same-host numbers are stack numbers. They are not a wide-area path.

## Results

### Connection setup (milliseconds, n = 32)

| Path | Cold median | Cold p95 | Warm median | Warm p95 | Selected path |
|---|---:|---:|---:|---:|---|
| Quinn, 127.0.0.1, certs outside the clock | 1.263 | 2.164 | 0.883 | 1.262 | loopback |
| Iroh, addresses known, `RelayMode::Disabled` | 7.315 | 8.336 | 1.061 | 1.702 | `Ip(192.168.0.164)` on the same host |
| Iroh, endpoint id + `https://iroh-relay.worldtree.network` only, IP transports cleared | 249.730 | 307.745 | 152.250 | 184.850 | relay URL only, every run |

Quinn cold min/max 1.035 / 3.496. A second cold run of the same binary was median 1.104, p95 1.399. Iroh-direct bind median 4.943 ms; the direct path was selected at the same moment as the first byte (cold_direct median 7.318). Relay-only bind median 3.904 ms, p95 4.400. Dialer `online()` on that run: median 311.530 ms, p95 315.057, min 299.717. First byte often landed before `online()` resolved. The listener's own `online()` on that run was 430.6 ms, and its address set contained only `Relay(https://iroh-relay.worldtree.network/)`.

The direct-path watch on the relay-only setup was 300 ms, because `clear_ip_transports()` means an IP path cannot appear. The hole-punch result is the 20 s NAT test below, not that watch.

A prior note of about 7 s for a cold Iroh dial is refuted for this locked endpoint against this relay, same host, n = 32. The time is the relay registration and the HTTPS net report, on the order of 200–330 ms, not bind and not a pkarr lookup (address lookup was cleared). A `presets::N0` cold dial was not measured.

An earlier "relay" setup that left IP transports enabled is not a relay latency. Its cold first byte (median 240.753 ms) became a local IP path, and its warm first byte was median 1.090 ms on `10.200.0.1` or `192.168.0.164`. Those warm numbers are a same-host shortcut.

### Throughput (256 MiB payload, one run, wall MiB/s)

| Path | 256 KiB down / up | 1 MiB down / up | Where the bytes went |
|---|---|---|---|
| Quinn | 433.66 / 435.19 | 471.10 / 554.67 | 127.0.0.1 |
| Iroh, addresses known | 450.04 / 434.24 | 423.38 / 428.20 | same host, selected `192.168.0.164` |
| Iroh, relay only, real relay | 16.37 / 16.19 | 16.38 / 15.46 | both peers on this host, hairpin through `45.76.77.97:443`; path stayed the relay URL |

Down is dialer to listener. Wall times for the relay-only 256 KiB run were 15637.5 ms and 15811.7 ms. The 1 MiB Quinn pair (471 vs 555) is single-run variance. The WebRTC figure to set beside these is 58.34 MiB/s down and 57.78 MiB/s up, 256 KiB messages, 64 MiB, loopback, from `docs/spikes/webrtc-native-interop/finding.md`. That figure and these Quinn / Iroh-direct figures are all one machine. The relay figure is one access link used twice (up and down), not two homes and not a peer-to-peer WAN.

### NAT

`sudo -n true` worked. Two network namespaces sat behind separate Linux MASQUERADE gateways on one host (bridge `10.210.0.1/24`, peer LANs `10.211.0.0/24` and `10.212.0.0/24`, relay namespace `10.210.0.2`). Conntrack MASQUERADE on Linux is port-preserving. This is a favorable NAT on one machine, not symmetric NAT and not the public internet. The lab was removed afterwards.

QAD off, matching the production configuration at measurement time: listener online 206.0 ms, address set was the relay URL plus its private `10.211.0.2:59243`, no mapped address. Dialer was given only the endpoint id and `http://10.210.0.2:3340`. First byte 24.9 ms (bind 6.5, connect 12.2). For 20 s both sides stayed on the relay. `DIRECT none`. A tcpdump on the relay veth showed the peer's SYN arriving as the NAT's WAN address `10.210.0.11`, so masquerade was in effect. First-byte time here is a local lab relay, not the WAN relay.

QAD on, two runs, local relay bound UDP 7842: the listener learned its mapped address at the same port as its private port (`10.210.0.10:45748` and `:50001`). First byte 7.4 ms and 6.9 ms, path relay. For 20 s the selected path stayed the relay. `DIRECT none` both runs. On the second run, tcpdump on the bridge saw 44 UDP datagrams from `10.210.0.11` to `10.210.0.10` and 36 the other way, every one UDP length 35. RFC 9000 §14.1 requires a packet containing an Initial to be at least 1200 bytes, so those datagrams were not QUIC Initials. Host `tcpdump -i any` does not see inside the peer namespaces, so delivery into the inner peer was not confirmed.

Iroh's own text says a connection usually migrates from the relay to a direct path, and that relays assist hole punching with QAD (`iroh-1.5.0/src/lib.rs` lines 107–114). With QAD off, this lab produced no reflexive address and no direct path. With QAD on, it learned a mapped address and sent 35-byte UDP, and still did not select an IP path within 20 s. The production relay has QAD off, so a production pair matches the first lab, not a punch.

### Cost

Release binaries, `default-features = false`, feature `tls-ring` only, QAD-off relay map, `CARGO_BUILD_JOBS=8`, separate target dirs, default release profile (no LTO override). These are not the bench binary, which links both stacks plus the relay server.

| Peer | Clean release build | Unstripped | Stripped | Unique normal deps |
|---|---:|---:|---:|---:|
| Quinn only | 36.3 s | 3,007,576 B (2.87 MiB) | 2,331,840 B | 55 |
| Iroh only | 99.2 s | 17,450,792 B (16.64 MiB) | 13,202,080 B | 224 |
| Both | 107.9 s | 18,097,728 B (17.26 MiB) | 13,678,448 B | 239 |

`cargo tree -p iroh-min -i quinn` matched nothing. `cargo tree -p quinn-min -i noq` matched nothing. `both-min` depends on `quinn` 0.11.12 and `noq` 1.5.0. Read: `noq-1.5.0/README.md` lines 14–15, "Noq started out as a fork of the excellent Quinn project." Replace means one QUIC stack, and that stack is noq, not the `quinn` crate. Beside means two stacks. They do not dedupe. Beside adds 15 packages and about 0.65 MiB unstripped over Iroh alone, and about six times the Quinn binary.

Idle, locked endpoint, tcpdump snaplen 128, bytes taken from the IP length field (Ethernet framing excluded). The only established remote TCP socket of bench pid 1891718, at about 4 s and again at about 59 s, was `192.168.0.164:56484 → 45.76.77.97:443`. After the first 5 s of that flow, span 63.2 s: inbound 24 packets / 6,247 bytes, outbound 35 packets / 3,151 bytes. Combined 9,398 bytes / 63.2 s = 8,922 IP-bytes per minute for one peer. Ten thousand such peers is 1.42 MiB/s (11.9 Mbit/s) of relay-facing IP bytes on one access link. That is one idle peer's keepalive fan-in, not a loaded relay and not a measurement of 10,000 peers. Read: client `PING_INTERVAL` is 15 s (`iroh-1.5.0` `socket/transports/relay/actor.rs:74`; server `iroh-relay-1.5.0` `protos/relay.rs:36`). The byte count is the measurement; the constant only explains the cadence.

Port 80 to `45.76.77.97` was startup only (4 packets / 555 bytes in, 6 / 450 out): the default captive-portal check, not idle. DNS in that window was A and AAAA for `iroh-relay.worldtree.network` to `192.168.0.90`. A answered `45.76.77.97`. AAAA was NODATA. No `dns.iroh.link` query was in that printed capture.

### What a default endpoint contacts, and the locked one

Read, `iroh-1.5.0` `endpoint/presets.rs` and `address_lookup/pkarr.rs`: `presets::N0` installs the crypto provider, `PkarrPublisher::n0_dns()`, `PkarrResolver::n0_dns()`, `DnsAddressLookup::n0_dns()`, and the default relay map. `N0_DNS_PKARR_RELAY_PROD` is `https://dns.iroh.link/pkarr`. Default relays (source, `defaults.rs`) are `use1-1`, `usw1-1`, `euc1-1`, and `aps1-1` under `relay.n0.iroh.link`, QAD port 7842. Portmapper defaults to enabled (UPnP / PCP / NAT-PMP).

Measured, `presets::N0` hold of about 18 s with a fresh key: the endpoint came online with home relay `https://usw1-1.relay.n0.iroh.link./` and published `Ip(23.93.161.1:43218)` and `Ip(23.93.161.1:48925)` in its address set (this host's LAN address is `192.168.0.164`). DNS answers included `dns.iroh.link` A `49.13.207.244` and `usw1-1` CNAME to `5.78.69.43`. The bench pid held TCP to `5.78.69.43:443` and `49.13.207.244:443`. The capture also contained SSDP to `239.255.255.250:1900`. That key was ephemeral.

Measured, locked hold: online Ok, address set was the first-party relay URL plus local interface addresses (IP transports were left on for that hold). Remote TCP was only `45.76.77.97:443`, plus the one-shot port-80 captive check and DNS for the relay name. To force relay-only as well, call `clear_ip_transports()` (native). The relay-only setup run's listener address contained only the relay URL.

The builder that contacts the first-party relay and not n0 is the locked endpoint above. DNS for `iroh-relay.worldtree.network` still happens. That resolver is the host's (`192.168.0.90` here), not n0.

The production relay admitted `SecretKey::generate()` with no shared token. Read: at measurement time the runbook documented the Iroh challenge without a shared token and the installed relay binary was iroh-relay v1.0.0. A 1.5.0 client moved bytes through it.

### Privacy

Iroh's endpoint id is the ed25519 public key (`EndpointId`). It is stable only if the secret is stored. This spike generated a new key per bind. Peers who are given the id can link later sessions to the same key. The relay learns that id and the client IP, and forwards encrypted packets; Iroh's crate docs say the relay cannot decode the payload (`lib.rs` lines 99–103). That last sentence is the project's claim, matching the TLS design, not something this spike decrypted and checked.

With QAD and hole punching, each peer learns the other's server-reflexive address. `clear_ip_transports()` keeps those addresses out of the path; the relay still sees the client IPs. The N0 hold put a public address into the endpoint's own address set.

Quinn today generates a new certificate per process (`identity()`), and the hub carries the fingerprint and the dial address (`signal.rs` QUIC offer is `fingerprint` plus `addr`). The hub sees the fingerprint and the signalling connection's address. The peer learns the dial address. There is no third-party relay.

WebRTC, as specified: no public STUN or TURN by default (`openspec/specs/mesh-transport/spec.md`, `ARCHITECTURE.md`). On a shared network the peer learns host candidates. Otherwise the bytes come from the HTTP seed. `ARCHITECTURE.md` rejects bundling TURN because a relay carries chunk bytes at the operator's cost, which the HTTP seed already does, with caching.

### Browsers

`cargo check --target wasm32-unknown-unknown` of a tiny crate depending on `iroh` 1.5.0 (`default-features = false`, `tls-ring`) succeeded. The wasm builder that type-checks is `presets::Minimal`, `clear_address_lookup()`, `RelayMode::Custom` of the first-party URL with QAD `None`, ALPN `mesh/1`. `clear_ip_transports` is `#[cfg(not(wasm_browser))]` (`endpoint.rs:507`; `wasm_browser` is wasm + unknown, `build.rs`). The browser endpoint has no IP transports, so the relay is the only path. `noq` 1.5.0 is still in that wasm tree (`cargo tree --target wasm32-unknown-unknown -i noq`).

This was not run in a browser and did not exchange a byte with a native peer. From the API (read) and from the relay-only throughput (measured): a wasm peer would reach a native peer only through the relay. Relayed chunk bytes cost the operator the same class of bandwidth as the HTTP seed (`ARCHITECTURE.md`, rejected alternative (e)). Where the existing WebRTC path already has a direct ICE candidate, the relay path is the worse one. Where ICE has no candidate, the wasm peer is in the same place it is today: the HTTP seed, unless the operator chooses to pay for relayed bytes.

### Signalling

`Kind::parse` accepts only `webrtc` and `quic` (`crates/mesh-transport/src/signal.rs`). An unknown name is ignored, so an `iroh` transport is additive.

For a native-to-native Iroh link the hub still has to introduce the two peers who want the same manifest. The link itself needs the endpoint id and a relay URL. Direct addresses are optional and, with this relay's QAD off, did not produce a direct path. If the relay URL is deployment configuration, the hub only needs to carry the endpoint id for that link.

Dropping signalling for the link entirely would need some other rendezvous. Pkarr and n0 DNS are that rendezvous, and the locked endpoint turns them off. The hub's job of matching peers to a manifest is not Iroh's job.

### Index bytes and iroh-blobs

Read, `crates/index-format/src/lib.rs`: a chunk address is a BEP 52 pieces root, SHA-256 merkle over 16 KiB blocks, SHA-1 also recorded, under an Ed25519-signed manifest. Read, docs.rs `iroh-blobs` 0.105.0: blobs are addressed by a 32-byte BLAKE3 hash, the crate says it is not production quality and points at 0.35 for that, and it was not compiled against `iroh` 1.5.0 here. BLAKE3 does not verify a SHA-256 pieces root. Storing the same bytes in iroh-blobs would be a second hash beside the signed manifest. It is not a verifier for this index.

### Maturity

Read, changelog fetched for tag v1.5.0, and `iroh-1.5.0/Cargo.toml.orig`: licence `MIT OR Apache-2.0` (same as this workspace), `rust-version = "1.91"`, edition 2024. MSRV is below the workspace toolchain, and this spike compiled it with 1.95.0.

Release dates in that changelog: 1.5.0 and 1.4.2 on 2026-11-19, 1.4.1 on 2026-10-21, 1.4.0 on 2026-10-20, 1.3.0 on 2026-09-28, 1.2.0 on 2026-09-09, 1.1.0 on 2026-08-25, 1.0.3 on 2026-07-20, 1.0.2 on 2026-07-06, 1.0.1 on 2026-06-29, 1.0.0 on 2026-06-15, rc.1 on 2026-05-27, rc.0 on 2026-05-07. Cadence is weeks to about a month.

The changelog text from 1.2.0 through 1.5.0 contains no line marked `breaking`. 1.1.0 has one (CustomAddr serialization, #4465). 1.0.0 versus rc.1 has two (`CaRootsConfig` renamed to `CaTlsConfig`, #4300; "Update to 1.0 dependencies", #4343). rc.0 and rc.1 carry many, including the switch to noq (#4005, #4287) and `SecretKey::generate` losing its `Rng` argument (#4075). The API break that matters for a long-lived dependency already happened at 1.0. The 1.x line since 1.2 has been quieter, on the evidence of that changelog's labels.

## What was not tested

- A `presets::N0` cold dial. The refuted 7 s figure might still describe that preset. It does not describe the locked endpoint.
- Two residential networks, symmetric NAT, or any path that is not this host, a lab on this host, or this host hairpinning through `45.76.77.97`.
- Whether the 35-byte lab datagrams were delivered into the peer namespace.
- The wasm peer in a browser, and a wasm-to-native byte.
- Whether `iroh-blobs` 0.105 or 0.35 compiles with `iroh` 1.5.0.
- HTTP seed throughput. The cost comparison with the seed is the bandwidth-accounting argument in `ARCHITECTURE.md`, not a speed contest.
- A loaded relay, and idle traffic from 10,000 peers. The 10,000-peer figure is the one measured peer multiplied by 10,000.
- QUIC address discovery against the production relay. Production discovery was disabled during this spike. The post-deployment address-mapping check is recorded above.

## Implications

(a) Replace Quinn with Iroh. One QUIC stack (noq). Same-host direct throughput matches Quinn, around 430–550 MiB/s, so a mutually reachable pair does not lose the loopback speed Quinn has. The new capability against the current relay is relay-only reachability: cold first byte about 250 ms median (p95 308 ms), warm about 152 ms (p95 185 ms), bulk about 16 MiB/s on a same-host hairpin through the real relay. Those bytes traverse the operator's relay, which is the cost `ARCHITECTURE.md` refused for TURN. Idle is about 8,922 IP-bytes per minute per peer, about 1.42 MiB/s at 10,000 peers, before any chunk. Binary about 16.6 MiB unstripped against Quinn's 2.9 MiB, and 224 crates against 55. The production relay is iroh-relay 1.0.0; a 1.5.0 client did work. Hole punching does not work with this relay's QAD off, including across two easy lab NATs.

(b) Iroh beside Quinn. This does not add a path that (a) lacks. Iroh with addresses known already covers the case Quinn covers, at the same same-host speed. Beside keeps a second QUIC implementation (`quinn` 0.11.12 and `noq` 1.5.0): 239 crates, 17.3 MiB unstripped, about 0.65 MiB and about 9 s of clean build over Iroh alone. It is a hedge against Iroh's API moving, paid as two stacks.

(c) Stay on Quinn. Native peers that cannot dial each other keep using the HTTP seed. Setup stays about 1 ms on loopback. There is no relay fan-in, no second stack, and no n0 contact. Home-NAT pairs stay on the seed, which is the current design.

## Recommendation

Prefer (c) until a selected direct path is measured through `https://iroh-relay.worldtree.network`.

Routability is the reason to switch, and the routability this relay provides today is relay-only. QAD is off in production. With QAD off, two favorable lab NATs stayed on the relay for 20 s. With QAD on, the lab learned a mapped address and sent 35-byte UDP, and still never selected an IP path in 20 s. Relayed bulk at about 16 MiB/s on a hairpin costs the operator the same class of bandwidth as serving the chunk from the seed. Local speed is not the differentiator: Iroh-direct matches Quinn.

If relay-only reachability is accepted as the product, choose (a) rather than (b). Iroh with known addresses already matches Quinn for peers that can dial each other, so the second stack does not buy a path.

Evidence that would change this: two residential NATs select an IP path via the production relay, with the punch traffic small beside a 256 KiB chunk, or an explicit decision that relay-only reachability is worth the idle fan-in and the dependency. The 7 s cold-dial note is not that evidence. It does not hold for the locked endpoint.
