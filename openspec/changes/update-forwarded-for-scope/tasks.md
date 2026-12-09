# Tasks

- [ ] Add `--forwarded-for-scope` (`request` default, `connection`) on the CLI and `Config`, and log one warning when `connection` has an empty trusted list
- [ ] Latch the walked address on the connection's `ObservedPeer` for `connection`; `request` stays a per-request walk; an accepted PROXY address still wins
- [ ] Run that latch on the first parsed request of any route, including mesh
- [ ] Test keep-alive: `connection` stores the first address both times; `request` stores each header; a missing first header latches the socket; a non-announce first request supplies the announce address; the mesh per-IP identity follows the latch
- [ ] Point `deploy/catalog/vm/catalog.service` at `--trusted-proxy 45.76.77.97/32 --forwarded-for-scope connection` and drop `--mesh-per-ip 4096`; explain it in `deploy/catalog/README.md`

Out of scope:

- Deploying the unit
- Editing `deploy/catalog/catalog.service`
- Enabling `--proxy-protocol`
