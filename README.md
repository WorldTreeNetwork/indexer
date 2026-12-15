# Indexer

A signed, verifiable catalogue of the Internet Archive's torrents, served by one Rust binary, with a website in this repository. It is independent of the Internet Archive and is not affiliated with it. It points to works held there. It hosts none of them.

## Where it runs

The website, Open Stacks, is <https://openstacks.worldtree.network>. The API is <https://catalog.worldtree.network>.

JSON:

- `GET /v1/items/{identifier}` — the visible record for one Archive identifier.
- `GET /v1/infohash/{hex}` — the visible records with that 40-hex-digit v1 infohash.
- `GET /v1/search` — title search by default at the API; explicit `mode=library` selects combined metadata ranking (see [library search](docs/library-search.md)). Parameters are `q`, `limit` (default 25, maximum 100), `offset`, and `type` (a mediatype, or `unclassified`). A single token that is an identifier, or 40 hex digits, is looked up directly. With a published search index, a query with no catalogue tokens and a specific `type` browses that hall in newest catalogue edition order; exact lookups take precedence. Hall pages use the search depth and read budgets, report `ranked: false` and `search_sequence`, and count only the selected type. Without a ready index, or without a specific type, an empty query returns no records.
- `GET /v1/catalog` — an unsigned JSON summary of the manifest in service: sequence, id, publisher key, chunk size, and segments.
- `GET /chunks/{root}` — one content-addressed chunk of the catalogue.

Torznab is `GET /api`. `t=caps` returns capabilities. `t=search`, `tvsearch`, `movie`, `music`, `audio`, and `book` search on `q`; a typed search returns only its own category family. A search with no `q` returns a feed ordered by catalogue edition, newest first, which is what client indexer tests and RSS polling ask for. Each hit links to the Archive's own `.torrent` for the item and also carries a magnet with the Archive's trackers and webseed. The handler does not read an API key.

For Prowlarr, add a Generic Torznab indexer with URL `https://catalog.worldtree.network`, API Path `/api`, and an empty API Key. The website’s ledger includes the category mapping and setup guide. Sonarr and Radarr will mostly fail to parse Archive titles as release names. Searches have no year, season, episode or quality fields; result dates describe the catalogue snapshot, and results carry no seeder or peer counts.

The catalogue is also a torrent:

- `GET /index.torrent`
- `GET /index.magnet`
- `GET /webseed/{name}/{path}` — webseed for that torrent, read from the same packs the API uses.

`GET /manifest` is the signed catalogue, the exact bytes the server adopted. `GET /healthz` returns status, sequence, manifest id, segment count, and chunk count.

### Planned / not yet public

- A BitTorrent tracker in this process (HTTP announce and scrape, and UDP). It is being taken off the public site. It is not how items are downloaded.
- A mesh in which readers trade catalogue chunks with each other.

## How to verify the catalogue

The publisher's Ed25519 public key (64 hex digits):

```
e762acb0882b36489dc43856061643c67b137291eb8edc381fc6ff860f146772
```

That is the key the public API reported as `publisher` on 2026-12-08. Treat the copy in this file as the one you trust. A key read back from the same host is not a check on that host.

Fetch `GET /manifest`. The file is the magic `IXSM`, a canonical body, and a 64-byte signature. Verification is strict Ed25519 over the prefix `index-format/manifest/v1\0` followed by the body, using the key above. The public key inside the body must be that same key. A body that is not in the one canonical encoding fails. The server adopts a manifest only after this check, and `/manifest` serves those bytes with an ETag equal to the SHA-256 of the file.

A chunk is accepted only when its length is the manifest's chunk size, its BEP 52 pieces root (a SHA-256 merkle tree over 16 KiB blocks) matches the manifest, and its SHA-1 matches the manifest. `GET /v1/catalog` is a JSON view for display. It is not the signed file.

## How downloads work

An item's files stay at the Internet Archive. This project does not seed them and does not host them. A catalogue record is the identifier, the v1 infohash (`btih`), the title, the size, the mediatype, and the collections.

On an item page, download and magnet actions appear only after Archive metadata confirms a public item. Restricted items link to the Archive for reading or borrowing with the visitor’s own login and show public browse/borrow availability and copy counts when available. Failed availability requests mean unknown availability. Missing or withdrawn items and failed metadata requests have distinct messages; neither offers these download actions. The site holds no Archive account credentials.

The website's magnet names the Archive's trackers `http://bt1.archive.org:6969/announce` and `http://bt2.archive.org:6969/announce`, the webseed `https://archive.org/download/`, and the item's own torrent file as `xs`. That file is the Archive's, at `https://archive.org/download/<identifier>/<identifier>_archive.torrent`. The torrent for the item `radio` announces those two trackers and lists Archive webseeds, including `https://archive.org/download/`.

## Browsing the website

The website explicitly requests library search by default, with shareable year and language filters and optional facet counts. Signed records supply identity and links; creator, year, language and match evidence are unsigned context. If library search is unavailable, use the explicit title retry; it clears metadata filters and restarts paging. Local implementation and verification do not approve production enablement: indexer-26s and indexer-mzg remain open release gates.

Choose a hall without search words to browse newest catalogue editions first. Result rows show lazy Archive thumbnails (hidden if loading fails) alongside the media glyph. Collection names link to catalogue item pages; a collection absent from the catalogue follows the normal item-not-found path.

Item pages show the signed catalogue record before Archive descriptions, files, viewers and collection members finish loading. Archive failures leave that record visible. These extra details come from archive.org and are outside the signed catalogue.

For a complete, non-exact multiword search with no matches, the site offers links that each remove one word, preserving the hall and resetting to page one. Loading, errors, truncated answers and lower-bound totals suppress those suggestions.

## Repository layout

- `crates/index-format` — the catalogue format: bounded segments, piece-aligned chunks, and an Ed25519-signed manifest. The default build does no filesystem, network, or threading, so it can compile for `wasm32`.
- `crates/library-format` — bounded unsigned metadata snapshots and language normalization, separate from signed catalogue formats.
- `crates/index-server` — the one binary: the JSON API, ranked title search, Torznab, and the catalogue torrent. `index-server gc` lists, and with `--delete` removes, pack files the installed catalogue no longer references.
- `crates/index-crawler` — scrapes the Archive (`full`, `refresh`, `rollup`) and publishes into a data directory. `--min-records` refuses a short first publish; `pubkey` prints the publisher key that `index-server serve` needs.
- `crates/index-load` — an open-loop load test against `index-server`.
- `crates/mesh-core` — the sans-IO protocol for trading verified catalogue chunks.
- `crates/mesh-transport` — WebRTC and QUIC for that protocol, plus a signalling hub. Native WebRTC and QUIC sit behind the `native-peer` feature. The server build does not link them.
- `src/` — the SvelteKit website.

## Build and run

The Rust toolchain is pinned in `rust-toolchain.toml`: channel 1.95.0, with the `wasm32-unknown-unknown` target.

```bash
cargo build -p index-server
cargo test -p index-format
cargo test -p index-server
cargo test -p index-crawler
cargo test -p index-load
cargo test -p mesh-core
cargo test -p mesh-transport
```

The website uses bun.

```bash
bun install
bun run dev
bun run dev:all
bun run check
bun run test:unit -- --run
```

`bun run dev` serves the site on port 5174. In development the site calls `/catalog`, which Vite proxies to `CATALOG_UPSTREAM`, or to `http://127.0.0.1:8787` when that variable is unset. `bun run dev:all` builds `index-server` in release, writes a synthetic catalogue under `.dev/catalog` on the first run, serves it on `127.0.0.1:8787`, and starts the site. To browse against the public API: `CATALOG_UPSTREAM=https://catalog.worldtree.network bun run dev`.

A local catalogue, without the website:

```bash
cargo build -p index-server
./target/debug/index-server fixture --out /tmp/wt-catalog
./target/debug/index-server serve --data /tmp/wt-catalog --publisher-key <key printed by fixture> --http 127.0.0.1:8080
```

For the website against this fixture, run `CATALOG_UPSTREAM=http://127.0.0.1:8080 bun run dev` in another terminal. The fixture has no library metadata: use the visible title retry to exercise title search. For configured library service and offline verification, see [library search](docs/library-search.md#operation-and-verification).

`fixture` writes a synthetic signed data directory and prints its public key. It refuses a directory that already holds a manifest. `serve` will not start unless `--publisher-key` is the key that signed that directory.

## Status

Checked against the public API on 2026-12-08: `/healthz`, `/v1/catalog`, `/v1/items/radio`, `/v1/search`, `/api?t=caps`, `/manifest` (file magic `IXSM`), `/index.torrent`, and `/index.magnet` all answered. `/v1/search?q=beethoven` returned ranked results (8,301 matches) in under a second, and an empty Torznab search returned the edition feed. The format, the server, the crawler, and the load tool are what the crate tests below cover.

Not in service:

- Mesh between readers. `mesh-core` and `mesh-transport` are in the tree and have specs. The website does not offer a mesh.
- Mirror mode for a home server. Nothing in this repository copies the public catalogue and re-serves it.
- Iroh as a mesh transport. It was compared with QUIC in `docs/spikes/iroh-vs-quic/`. The transports in the tree are WebRTC and QUIC.

The binary can still open a tracker socket and a mesh signalling route. Those are the two entries under "Planned / not yet public".

## Pointers

- [ARCHITECTURE.md](ARCHITECTURE.md) — why the system is shaped this way.
- [openspec/specs/](openspec/specs/) — the behaviour that is in force.
- [docs/LEARNINGS.md](docs/LEARNINGS.md) — dated notes from building it.
- [deploy/catalog/README.md](deploy/catalog/README.md) — how the public API is deployed.
- [LICENSE](LICENSE) — MIT.
