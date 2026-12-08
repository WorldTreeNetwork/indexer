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
