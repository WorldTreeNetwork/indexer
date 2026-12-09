# Tasks

- [ ] Add `--forwarded-for-scope` (`request` default, `connection`) on the CLI and `Config`, and log one warning when `connection` has an empty trusted list
- [ ] Latch the walked address on the connection's `ObservedPeer` for `connection`; `request` stays a per-request walk; an accepted PROXY address still wins
- [ ] Run that latch on the first parsed request of any route, including mesh
- [ ] Test keep-alive: `connection` stores the first address both times; `request` stores each header; a missing first header latches the socket; a non-announce first request supplies the announce address; the mesh per-IP identity follows the latch
- [ ] Under `connection`, close a trusted peer's first head that is not all CRLF, with no peer stored. The scenario is "a first head the proxy did not stamp stores nothing"
- [ ] Point `deploy/catalog/vm/catalog.service` at `--trusted-proxy 45.76.77.97/32 --forwarded-for-scope connection` and drop `--mesh-per-ip 4096` in the same change as that close; explain both in `deploy/catalog/README.md`

Owed from advise 2026-12-09 (fable-arch-review, send-back). See `reviews/2026-12-09-advise.md`.

- [x] Threat: the forge is confirmed, not refuted. Gateway `7748f64d` rewrites the bare-LF head into a buffer whose first `\n\n` still carries `203.0.113.66`, and the stamp `45.76.77.97` is after that. Bytes are in `design.md`
- [x] Rule: the `serve-tracker` delta refuses that head under `connection` (scenario "a first head the proxy did not stamp stores nothing"); `design.md` records the threat and the server-side close
- [ ] Gate order: the unit's `--trusted-proxy 45.76.77.97/32` lands only in the same change as the close above. It is not on the unit yet

Out of scope:

- Deploying the unit
- Editing `deploy/catalog/catalog.service`
- Enabling `--proxy-protocol`
