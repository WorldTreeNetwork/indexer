# add-serve-tracker

> **ACTIVE BUILD**

## Why
The index is only useful to a BitTorrent client if something will answer
announces for its infohashes. `index-server` already serves the bytes and
the Torznab magnets (indexer-7kz.7 at 21b5ef7, indexer-7kz.3 at 5444fee).
This change makes the same process the HTTP and UDP tracker those magnets
can name, for infohashes the index actually contains, plus infohashes a
later lane registers explicitly (the index published as its own torrent).

## What
- A `tracker` module in `crates/index-server`: `GET`/`POST /announce` and
  `/scrape` (BEP 3, compact peers BEP 23, `peers6` BEP 7) merged into
  `app::router`, and one UDP socket (BEP 15, including the 2016 IPv6 stride)
  spawned from `app::start`.
- Swarms only for infohashes in the current snapshot, or registered with
  `AppState::register_tracked_infohash`. Membership is checked once per
  swarm and remembered; it is not an `Index` lookup on the hot path.
- In-memory peer tables with hard caps, expiry, and eviction. No accounts,
  no ratio accounting, no peer persistence.
- When `torznab.trackers` is empty and the operator set the tracker's public
  announce URLs, Torznab magnets carry those URLs. An explicit
  `--torznab-tracker` list still wins.
- Capability `serve-tracker` (ADDED).

## Impact
- Capabilities: ADDED `serve-tracker`
- ADRs: none (design.md records the protocol, the membership cost model, and the bounds)

## User journey & surfaces
No new UI because the outcome is the BitTorrent tracker protocol clients
already speak. An operator runs `index-server serve` and, if the machine
has a public name, passes `--tracker-announce` once per URL clients should
use. The process cannot discover that name itself.

Working: two clients that announce a mirrored infohash each receive the
other's address in the peer list, over HTTP and over UDP.
Empty: a mirrored infohash nobody is seeding returns an empty peer list
and zero scrape counts.
Failed: an infohash that is not mirrored and not registered is refused;
a UDP announce without a valid connection id is refused; a peer that does
not re-announce disappears after expiry.
Off: with no `--tracker-announce` and no `--torznab-tracker`, magnets stay
tracker-less and the tracker still answers anyone who already knows the
bind address.

## Out of scope
- Mirroring torrent content, a search UI, accounts, passkeys, or ratio
  accounting (campaign non-goals).
- Persisting peers across restarts, and multi-node clustering.
- DHT, peer exchange, BEP 41 extension bytes (trailing UDP bytes are
  ignored, not negotiated).
- A cheaper membership structure inside `index-format` (the cost model
  below stays in this crate; undo is a later change that adds one).
- Advertising seeder counts inside Torznab (magnets gain `tr` only).
- TLS, and guessing a public hostname from the bind address.
