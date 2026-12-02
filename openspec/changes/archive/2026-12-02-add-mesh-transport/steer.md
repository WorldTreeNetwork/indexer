# Steer: add-mesh-transport

No new human decision. The grant on `indexer-7kz` covers this node.
DECISION 4 (reliable ordered whole messages) and the spike
`webrtc-native-interop` (go, `docs/spikes/webrtc-native-interop/finding.md`)
settle the transport. This file records how those apply here.

## Carried in

- DECISION 4. WebRTC data channel `ordered: true`, neither `maxRetransmits`
  nor `maxPacketLifeTime`. QUIC: one bidirectional stream per mesh session,
  `u32` big-endian length prefix, no datagrams. Failure calls `close_session`.
- Spike go. Native stack is str0m 0.26 (`rust-crypto`), not webrtc-rs and
  not libdatachannel. Negotiate `a=max-message-size:1048576` (browser offer
  munged before `setLocalDescription`; native answer via
  `set_sctp_max_message_size`). Report `min(negotiated, 1 MiB)` as
  `open_session` capacity. Raise the SCTP buffered amount above one message.
  mesh-core already slices `Data` to `send_limit - 32`, so the transport
  does not fragment and mesh-core does not change. FACT 23's fragmentation
  route is not built.
- STUN list defaults to empty. No hard-coded public STUN server. No TURN.
  Symmetric NAT falls back to `GET /chunks/{root}`.
- Signalling is in-memory in the one process. Peers are anonymous. The
  server assigns unguessable connection ids. Session ids are 16 random
  bytes chosen by the offerer and bound to the two connections.

## One change

QUIC stays in this change. Its byte shape is DECISION 4, and the spike
removed the WebRTC unknown. Splitting QUIC into a second change would not
remove a decision.
