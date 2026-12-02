---
spike_id: webrtc-native-interop
hypothesis_id: null
source_synthesis: null
run_at: 2026-12-02T03:04:31Z
time_spent_min: 45
verdict: go
version-pinned: str0m@0.26.0 (default-features = false, features = ["rust-crypto"]); wasm-bindgen@0.2.130; Chromium 158.0.8127.88
---

# Spike: native Rust WebRTC data channels with browser WASM peers

## Claim Tested

A native Rust peer can hold WebRTC data channels with browser WASM peers at useful throughput.

The node (`indexer-7kz.9`) also asked the spike to settle, with a running prototype:

- which native stack interoperates with Chromium data channels, ordered and reliable;
- what message size each side actually enforces, and whether either side can be raised above the 262144 default;
- how that interacts with mesh-core, which treats one channel message as one mesh message and slices a chunk to `send_limit - 32`;
- measured throughput for 256 KiB messages, both directions, on loopback, against a stated pass line;
- that the browser side of the same crate is wasm32 and uses the browser's `RTCPeerConnection` through `web-sys`, not a Rust WebRTC stack compiled to wasm.

## Minimal Test

Isolated crate `wrtc-spike` (not a workspace member), copied under `spike/`. The native bin `spike <www-dir> <port>` serves the page and signals over HTTP POST. The same crate builds as a wasm32 lib. `wasm-bindgen 0.2.130 --target web` emits `www/pkg`, and `www/index.html` calls `run()`. The data channel is labelled `mesh`, created by the browser with `ordered: true` and neither `maxRetransmits` nor `maxPacketLifeTime`. No ICE servers: host candidates on `127.0.0.1` only.

Headless Chromium 158 (`--headless=new --no-sandbox --disable-gpu --disable-features=WebRtcHideLocalIpsWithMdns --allow-loopback-in-peer-connection`, fresh `--user-data-dir`) loads the page. The page probes message sizes both ways, then moves 64 MiB each way and checks order, then tries one byte past the negotiated maximum.

Three runs, all release builds:

1. **diag** — `SPIKE_MAX_MSG=262144`, `SPIKE_BUFFER=131072` (str0m's default SCTP buffered amount). Explains the earlier prototype's `{"error":"down timed out"}`.
2. **fixed** — same max message, buffered amount raised to 16 MiB. This is the 256 KiB throughput measurement.
3. **munge** — `SPIKE_MAX_MSG=1048576`, buffer 16 MiB, page loaded as `/?mms=1048576` so the wasm side rewrites `a=max-message-size` in the offer before `setLocalDescription`.

Pass line, chosen before reading the bulk numbers off as a verdict: **at least 4 MiB/s sustained in each direction**, of messages at the default chunk size (256 KiB) or larger, over at least 64 MiB, ordered and complete, on loopback. That is about 32 Mbps, enough for one peer to serve about 16 default chunks per second, so a few peers can take load off a small HTTP seed. Loopback measures the stacks, not the path. A single chunk still has to finish well under mesh-core's 2000 ms unavailable timeout; 4 MiB/s puts a 256 KiB chunk at about 60 ms. Below about 1 MiB/s the mesh would be slower than a modest HTTP seed and the claim would be no-go.

## Evidence

Raw browser JSON and filtered native logs: `evidence.log`. Sources and the three-run script: `spike/`. Re-run: `repro-command.sh`.

Channel open, every successful run, native log:

```
CHANNEL_OPEN mesh Some(ChannelConfig { label: "mesh", ordered: true, reliability: Reliable, negotiated: None, protocol: "" })
```

Open time reported by the page: 10–11 ms.

### What is enforced

Chromium 158, with no SDP edit, puts `a=max-message-size:262144` in the offer and enforces it. `RTCDataChannel.send` of 262145 bytes throws `Trying to send message larger than max-message-size`. `pc.sctp.maxMessageSize` was 262144. str0m's `set_sctp_max_message_size` is the local receive limit and the value advertised in the answer; the default local limit is also 262144. str0m rejects a write larger than the remote limit with `outbound packet larger than maximum message size` and leaves the channel open.

str0m 0.26 `Channel::write` is all-or-nothing: `Ok(false)` when the message does not fit in `sctp.available()`, and `available` is `max_buffered_amount` minus what is already buffered. The default `sctp_max_buffered_amount` is **131072** (128 KiB). A 256 KiB message never queues. That is the earlier prototype's `down timed out`: the channel was open and ICE was connected; the native side could not enqueue the message. `set_sctp_max_buffered_amount` raises the cap. It does not change the remote receive limit.

diag (buffer 128 KiB, negotiated 262144):

| size | native → browser | browser → native |
|---:|---|---|
| 16384, 65536, 131072 | ok | ok |
| 262112, 262143, 262144 | `fail blocked` | ok |
| 262145 | fail | send throws |

fixed (buffer 16 MiB, negotiated 262144): every size through **262144 ok both ways**. 262145 fails both ways (native: `outbound packet larger than maximum message size`; browser: send throws). Channel stays open.

### Chromium accepts a higher cap

`createOffer` still emits `a=max-message-size:262144` (`offer_raw_mms: 262144`). Rewriting that line to 1048576 **before** `setLocalDescription` is honored: `offer_local_mms` and `browser_maxMessageSize` stay 1048576. str0m's `set_sctp_max_message_size(1048576)` makes the answer advertise 1048576 with no answer munging (`answer_raw_mms: 1048576`).

munge run: 300000, 524288 and **1048576 ok both ways**. 1048577 fails both ways the same way as 262145 did at the default cap. Not tested above 1 MiB, because mesh-core's `MAX_RECV` is 1 MiB.

A first munge attempt returned an empty page. The spike's static server treated `/?mms=1048576` as a path and did not map it to `index.html`. That was a harness bug. The sources under `spike/` strip the query string. The numbers above are the retry after that fix (`run-munge3` in the scratch log).

### Throughput (loopback, 64 MiB, ordered_complete true both ways)

| run | piece | down (native → browser) | up (browser → native) |
|---|---:|---|---|
| diag, buffer 128 KiB | 131072 × 512 | 10.55 MiB/s (browser 6068 ms) | 65.78 MiB/s (native 973 ms) |
| fixed, buffer 16 MiB | 262144 × 256 | **58.34 MiB/s** (browser 1097 ms; native send 842.5 ms) | **57.78 MiB/s** (native 1108 ms, browser 1116 ms) |
| munge, buffer 16 MiB | 1048576 × 64 | **47.18 MiB/s** (browser 1356 ms; native send 878.6 ms) | **42.24 MiB/s** (native 1515 ms, browser 1546 ms) |

Both production-shaped runs clear 4 MiB/s by about 10×. One 256 KiB message at the fixed rate is well under 50 ms, inside the 2000 ms unavailable timeout.

### Drive constraints that the transport must keep

- str0m is sans-IO. Exactly one mutation (one `handle_input` or one successful channel write), then drain `poll_output` until timeout, before the next mutation. A `WouldBlock` UDP send stays pending; do not mutate until that datagram is sent.
- Linux default UDP `wmem`/`rmem` is 212992 bytes, smaller than one 256 KiB SCTP burst. The spike sets the socket nonblocking and `SO_SNDBUF`/`SO_RCVBUF` to 8 MiB. Chromium logs `UDP send ... failed with error 11` (EAGAIN) during the successful 58 MiB/s run. The transfer still completed.
- No STUN. Host candidates only, which is enough on loopback and is the configuration this campaign defaults to (an empty STUN list).

### Browser target

`str0m` is a dependency only under `cfg(not(target_arch = "wasm32"))`. The wasm32 lib uses `web-sys` `RtcPeerConnection` and was what Chromium executed: the native log shows `GET /pkg/wrtc_spike.js` and `GET /pkg/wrtc_spike_bg.wasm` before the offer. `webrtc-rs` and libdatachannel were not built. str0m interoperated, and it is sans-IO in the same sense as mesh-core, so there is no reason to take on either alternative.

### What this means for mesh-core

mesh-core already requires one channel message per mesh message and already slices `Data` and `ManifestData` to `send_limit - DATA_OVERHEAD` (32 bytes) in `Mesh::next_upload`. `open_session` refuses a capacity below 16 KiB and clamps to at most 1 MiB.

So the transport does **not** fragment mesh messages, and mesh-core does **not** change:

- Negotiate `a=max-message-size` of 1048576. An offering browser munges the offer before `setLocalDescription`. An answering browser munges its own answer before `setLocalDescription` and applies the offer as received (addendum below). Native `set_sctp_max_message_size(1048576)` advertises 1048576 without munging.
- Report `min(negotiated, 1 MiB)` as `open_session`'s transport capacity. Never report a capacity larger than one channel message.
- Raise str0m's SCTP buffered amount above one full message (the spike used 16 MiB) and keep the single-mutation drive loop plus a socket buffer larger than one message.
- A session that stays at the default 262144 still works: mesh-core sends a 256 KiB chunk as two `Data` messages. Prefer 1 MiB so a default chunk is one `Data` message and the session capacity matches mesh-core's maximum.

FACT 23 expected transport-level fragmentation because both sides advertised 262144. That advertisement is Chromium's default, not a hard cap, and mesh-core already slices to the reported capacity. Fragmentation in the transport would duplicate that and is not the route to build.

## Addendum: Chromium as the answerer

The three runs above are the browser offering. This addendum is one run where native str0m creates the offer, plus a browser-to-browser run. Same Chromium 158.0.8127.88, same str0m 0.26.0, SCTP buffer 16 MiB, `SPIKE_MAX_MSG=1048576`, page query `mms=1048576`. The offer SDP is applied as received. The answering page rewrites `a=max-message-size` in its own answer, then calls `setLocalDescription`. Scripts: `spike/run-answerer.sh` and `spike/run-b2b.sh`.

### Native offers, Chromium answers

`createAnswer` still emits 262144 (`answer_raw_mms`). After the rewrite, `answer_set_mms` and `answer_local_mms` stay 1048576. The native peer logs `NATIVE_GOT_ANSWER mms=1048576`. The native offer itself is 1048576 (`NATIVE_OFFER`, `offer_raw_mms`), from `set_sctp_max_message_size`, with no offer munging. `browser_maxMessageSize` is 1048576. The channel opens in 10 ms.

Probes from 16384 through 1048576 succeed both ways. 1048577 fails both ways and the channel stays open: native `outbound packet larger than maximum message size`, browser `RTCDataChannel.send` throws `Trying to send message larger than max-message-size`.

Bulk, 64 MiB, piece 1048576, 64 messages, `ordered_complete` true: down (native → browser) 46.61 MiB/s (browser 1373 ms; native send 897.6 ms), up (browser → native) 43.58 MiB/s (native 1468 ms, browser 1496 ms).

The munged answer is honored on this path. The contract keeps 1048576 here. A browser that did not keep the rewrite would leave the unmunged 262144, and mesh-core already slices a 256 KiB chunk into two Data messages at that capacity.

### Browser to browser

Two headless pages, same flags, separate user-data directories. The offering page munges its offer. The answering page munges its answer. The offerer applies the answer as received.

| side | raw SDP | after its own rewrite | remote description as received | maxMessageSize | 300000 and 1048576 | 1048577 |
|---|---|---|---|---:|---|---|
| offerer | offer 262144 | local 1048576 | answer 1048576 | 1048576 | sent and received | send throws |
| answerer | answer 262144 | local 1048576 | offer 1048576 | 1048576 | sent and received | send throws |

Both pages enforce the munged ceiling. This path was not part of the original pass-line bulk sample. The go verdict is unchanged.

## Verdict: go

str0m 0.26 holds an ordered, reliable Chromium data channel. With the SCTP buffer raised, 256 KiB messages move both ways at about 58 MiB/s over 64 MiB, ordered and complete, against a 4 MiB/s pass line. Chromium honors an offer munged to 1 MiB and enforces that exact ceiling; 1 MiB messages move at about 47 and 42 MiB/s. The addendum shows the same ceiling when Chromium answers, and between two Chromium pages. The browser half of the crate is wasm32 plus `web-sys`. mesh-core and the default chunk size stay as they are: the transport reports the negotiated channel maximum as the session capacity.

confidence: high
verification: empirically-tested
spike-artifact: docs/spikes/webrtc-native-interop/finding.md
