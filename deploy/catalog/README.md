# Catalog backend on Mjolnir

`https://catalog.worldtree.network` is `index-server` running in a Mjolnir VM
on the production host (`root@45.76.77.97`). Moved off the bare host on
2026-12-06 (bead indexer-htp).

| Piece | Where |
| --- | --- |
| VM | `L8fUCdVsECbp8MKoeFvMXw`, hostname `catalog`, `ubuntu-24.04`, 4 vCPU, 8 GiB, `restart_policy: always`, guest IP `10.201.138.138` |
| Server | `catalog.service` in the VM: `index-server serve` on `0.0.0.0:8097`, user `catalog` (uid 990) | 
| Crawler | `catalog-crawl.service` in the VM: `index-crawler full`, started by hand, exits when done |
| Index data drive | btrfs subvolume `/var/lib/mjolnir/btrfs/@volumes/catalog-data` (virtio-fs tag `catalog-data`) → `/var/lib/catalog/data` |
| Crawler state drive | ext4 `/var/lib/mjolnir/volumes/catalog-state` (tag `catalog-state`) → `/var/lib/catalog/state` |
| Signing key | VM rootfs `/var/lib/catalog/keys/signing.key` (0600); original still on the host at `/var/lib/catalog/keys/` |
| Route | `/etc/mjolnir/gateway.d/catalog.toml` → `10.201.138.138:8097` |
| TLS | `[[cert]]` for the hostname in `/etc/mjolnir/gateway.toml` |

Files in this directory: `vm/` holds the units and fstab installed in the VM;
`gateway-catalog.toml` is the route; `catalog.service` and
`catalog-crawl.service` are the old host units (disabled on the host, kept for
rollback).

The drives are virtio-fs shares (`extra_mounts` on spawn). The host allows
exactly these two paths through `MJOLNIR_ALLOWED_MOUNT_PREFIXES` in
`/etc/mjolnir/env` (mjolnir branch `catalog-mount-prefixes`). The server
re-reads the manifest every 60 s, so a crawl publishes without a restart.

## Deploy

```bash
bun run deploy:catalog                       # build index-server, swap into the VM, restart, verify
scripts/deploy-catalog.sh --crawler          # also swap index-crawler
scripts/deploy-catalog.sh --units            # also install vm/*.service and the gateway route
scripts/deploy-catalog.sh --rollback         # restore index-server.prev
```

Needs Docker locally, SSH to the host, and `mj` logged in (`cloud` profile).

## Crawl

```bash
mj exec --profile cloud L8fUCdVsECbp8MKoeFvMXw 'systemctl start catalog-crawl'
```

A full crawl peaked at 5.7 GiB and 7.5 h of CPU on the host.

## Search index

`index-server serve` keeps a ranked title index (embedded Tantivy) for
`/v1/search` and Torznab `q` searches. It is on by default and lives in
`<data>/search`, which here is on the `catalog-data` drive. It is derived
state: delete it and the server rebuilds it from the signed catalogue, and
searches fall back to the unranked title scan until the new index is
published.

| Flag | Default | Meaning |
| --- | --- | --- |
| `--search on\|off` | `on` | `off` serves the title scan only and creates no search directory |
| `--search-dir` | `<data>/search` | where the index generations live |
| `--search-threads` | 4 | Tantivy threads per query |
| `--search-index-threads` | half the cores (at least 1, at most 8) | Tantivy indexing threads |
| `--search-writer-heap` | 320 | indexing writer heap, MB |
| `--search-max-depth` | 10000 | largest offset + limit of a ranked page; past it a reply carries `truncated: "depth"` (Torznab: `X-Torznab-Truncated: depth`) |

Sizing, from the 129M-record spike
(`docs/spikes/title-index-at-scale/finding.md`):

- Disk: about 12 GB for one index generation at 129M records (11.6-11.7 GB
  measured). A rebuild for a new edition writes beside the live one, so budget
  two generations on the data drive on top of the packs.
- First build measured on this VM, 2026-12-08, with the old default of 4
  indexing threads plus Tantivy's 4 merge threads: 83 minutes for 90.9M
  records (78 min of indexing, then 5 min of final merges before publish;
  6.8 GB on disk). That run used every vCPU and logged nothing until publish.
  The spike's 12 minutes was scaled from a 10M run on a 12-thread laptop with
  merges off.
- Thread pools: indexing threads default to half the cores, at least 1 and at
  most 8. `--search-index-threads` overrides that. Merge threads use Tantivy
  0.27's `IndexWriterOptions` `num_merge_threads` (the library default is 4)
  and are capped so indexing + merging stays within the core count. The floor
  is 1, because a count of 0 makes Rayon take every core; on one core, or when
  the override already uses every core, the sum is one over. On this 4 vCPU VM
  the default is 2 indexing threads and 2 merge threads.
- Progress: about every 30 seconds a rebuild or catch-up logs records indexed,
  the total when the walk knows it (a catch-up does; a newest-wins rebuild does
  not, until it finishes), the rate, and the elapsed time. The indexing,
  merge-wait, and publish phases each log their duration.
- Serving: about 2 GiB resident after warm-up, mostly mapped file pages.
- The spike's VM budget was 8 vCPUs, 16 GiB and a 100 GB SSD. This VM is
  4 vCPUs and 8 GiB, so check the data drive's free space and the first
  rebuild's duration before the catalogue grows to that size.

Until the first build is published, search replies carry `ranked: false`; check
`journalctl -u catalog` for the indexer's progress.

## Client address

`--trusted-proxy <cidr>` is repeatable and defaults to none. With no value,
HTTP announces, membership, and mesh signalling use the TCP socket address
and ignore `X-Forwarded-For`.

`--forwarded-for-scope` is `request` (the default) or `connection`.
`request` walks `X-Forwarded-For` on every request. Use it for a proxy
that sets the header on every request and may reuse one upstream
connection for different clients (nginx, Caddy). `connection` resolves
the address once, from the first request the server parses on that TCP
connection, whatever the route, and reuses it. A later `X-Forwarded-For`
on that connection is ignored. A first request with no usable header
latches the socket address. An accepted PROXY header, when
`--proxy-protocol` is on, still wins, and the scope does not apply.

When the TCP peer is inside a trusted CIDR, the server walks
`X-Forwarded-For` from the right and takes the first address that is not
itself trusted. A token that does not parse, including an empty token,
ends the walk and the socket address is used. The walk does not skip that
token. A missing header, or a header whose every address is trusted, also
keeps the socket. A token parses as an IP, `[ip]`, `ipv4:port`, or
`[ipv6]:port`. The port is not stored. IPv4-mapped IPv6 is folded to IPv4.

That one address is the HTTP tracker peer, the membership source (then one
IPv4 address or one IPv6 /64), and the mesh observed source. The mesh
per-IP cap and the QUIC rewrite of a private host address both use it.
UDP announces stay on the datagram source and do not read the scope.
`ip`, `ipv4`, and `ipv6` query parameters stay ignored.

`connection` is the scope for the Mjolnir gateway. Gateway `7748f64d`
replaces `X-Forwarded-For` with the connection's peer address on the
first request of each client connection and copies later requests raw.
It speaks HTTP/1.1 to this server and maps one client connection to one
backend connection. It does not send PROXY protocol, so
`--proxy-protocol` stays off.

The gateway ends that first head at `\r\n\r\n` and copies a bare LF
through. Under `connection`, when the TCP peer is inside a trusted CIDR,
this server reads the first head on that connection's task before
serving it. A bare LF, a bare CR, or a head that begins with `\r\n`
closes the connection with no HTTP response and stores no peer. A head
of 8192 bytes with no `\r\n\r\n`, or no terminator within 5 seconds,
closes the same way. A head whose line endings are all CRLF is served,
and the latch is the walk of that head. `request` does not do this read.
A peer outside the trusted list is not pre-read.

`deploy/catalog/vm/catalog.service` sets
`--trusted-proxy 45.76.77.97/32 --forwarded-for-scope connection`.
`45.76.77.97` is the TCP address the guest sees for gateway connections.
The unit does not pass `--mesh-per-ip`, so the cap is the flag default
of 32. That cap fails closed against a forged mesh identity. It fails
open for availability if the gateway stops stamping the first request:
every client then shares the gateway address and those 32 slots.
`deploy/catalog/catalog.service` is a different unit. It still passes
`--mesh-per-ip 4096` and does not set `--trusted-proxy`.

A trusted CIDR can set any client address. Do not set `0.0.0.0/0` or
`::/0`. A host-local client that reaches the guest as `45.76.77.97` is
that trusted peer and can name any address in `X-Forwarded-For` on the
first request of its connection. The unit listens on `0.0.0.0:8097`.

`--forwarded-for-scope connection` with an empty trusted list still
starts, logs one warning, and serves every connection as today.

`--proxy-protocol` defaults to off. Off, the listener reads no PROXY
header. With the flag on, a connection from a trusted peer starts with
one PROXY protocol header, version 1 or 2. The source address in that
header is the client address for every request on the connection, and
`X-Forwarded-For` is ignored for the whole connection. A missing or
malformed header is closed with no HTTP response. A peer outside the
trusted list is served as today: a PROXY-looking prefix is a bad HTTP
request. v1 `UNKNOWN` and v2 `LOCAL` carry no address, so the socket
address is used and `X-Forwarded-For` is ignored. A health check from
the proxy itself looks like that. If the flag is on and no
`--trusted-proxy` is set, the process still starts, logs one warning,
and serves every connection as today. The VM unit does not enable it.

`--tracker-udp 127.0.0.1:6969` stays on the unit. Omitting it binds
`0.0.0.0:6969`. There is no switch that turns the UDP tracker off.

## Pack garbage collection

`index-server gc` removes segment files the installed manifest no longer
names. It is a separate command. `serve` and the crawler do not run it.

```bash
index-server gc --data /var/lib/catalog/data --publisher-key <64 hex>
index-server gc --data /var/lib/catalog/data --publisher-key <64 hex> --delete
```

With no `--delete` the command lists each eligible file and its length, then
a total, and removes nothing. `--delete` unlinks those files and prints the
same totals. `--grace` defaults to `24h` (`Nh`, `Nm`, `Ns`, or a number of
seconds). A file is eligible when it is a direct child of `segments/`, the
verified manifest does not name it, and its own modification time is strictly
older than the grace period.

The command refuses when the data directory or `manifest.ixsm` is missing,
when the publisher lock is held, or when the manifest does not verify with
`--publisher-key`. It leaves the manifest, listed packs, `.publish.lock`,
`<data>/search`, and every path outside `segments/` in place.

Run it in the catalog VM (`L8fUCdVsECbp8MKoeFvMXw`), on
`/var/lib/catalog/data`, where the crawler runs. The publisher lock is local
to one kernel and does not cross the virtio-fs mount, so a collector on the
host does not exclude a crawl in the guest.

Resume or reset a crashed crawl before `--delete`. After a crash,
`emit.json` names packs that no manifest lists. Once they are older than
the grace period, `--delete` removes them. Resume then spends the rest of
the crawl and fails at install because a pack is missing. The installed
manifest and the packs it lists stay.

## Rebuild the VM

Spawn with both drives (the CLI has no flag for `extra_mounts`):

```bash
curl -X POST https://api.vm.worldtree.network/api/vms -H "authorization: Bearer $TOKEN" \
  -H 'content-type: application/json' -d '{"base_image":"ubuntu-24.04","memory_mb":8192,"vcpus":4,
  "restart_policy":"always","extra_mounts":[
   {"tag":"catalog-data","path":"/var/lib/mjolnir/btrfs/@volumes/catalog-data"},
   {"tag":"catalog-state","path":"/var/lib/mjolnir/volumes/catalog-state"}]}'
```

Then, on the host with `R=/var/lib/mjolnir/btrfs/@vms/<id>`: install the two
binaries into `$R/usr/local/bin`, `vm/*.service` into `$R/etc/systemd/system`,
append `vm/fstab` to `$R/etc/fstab`, create `$R/var/lib/catalog/{data,state,keys}`
owned 990:984, copy the signing key. In the guest: create group `catalog`
(984) and user `catalog` (990), `mount -a`, `systemctl enable --now catalog`.
Update `CATALOG_VM` in `scripts/deploy-catalog.sh` and the backend IP in
`gateway-catalog.toml` (the guest IP follows the VM id).

## Roll back to the host service

```bash
ssh root@45.76.77.97 'cp /etc/mjolnir/gateway.d.catalog.toml.bak-host /etc/mjolnir/gateway.d/catalog.toml \
  && systemctl enable --now catalog && systemctl reload mjolnir-gateway'
```

The host copy in `/var/lib/catalog` is frozen at the cutover; anything the VM
crawled since lives only on the drives.

## Check

```bash
curl -s https://catalog.worldtree.network/healthz
mj exec --profile cloud L8fUCdVsECbp8MKoeFvMXw 'systemctl status catalog --no-pager; journalctl -u catalog -n 50 --no-pager'
```
