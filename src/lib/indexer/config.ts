/**
 * Where the site finds the catalog. In dev the site calls `/catalog`, which
 * Vite proxies (see vite.config.ts: `bun run dev:catalog`, or
 * CATALOG_UPSTREAM=https://catalog.worldtree.network). A build calls the
 * public catalog unless VITE_CATALOG_URL says otherwise.
 */
const PUBLIC_ORIGIN = 'https://catalog.worldtree.network';

export const CATALOG_URL: string =
	(import.meta.env.VITE_CATALOG_URL as string | undefined) ??
	(import.meta.env.DEV ? '/catalog' : PUBLIC_ORIGIN);

/** Public addresses, for display and for software other than this site. */
export const ENDPOINTS = {
	origin: PUBLIC_ORIGIN,
	torznab: `${PUBLIC_ORIGIN}/api`,
	// TODO remove with indexer-scy — home page still lists this tracker endpoint
	announceUdp: 'udp://catalog.worldtree.network:6969/announce',
	indexTorrent: `${PUBLIC_ORIGIN}/index.torrent`,
	indexMagnet: `${PUBLIC_ORIGIN}/index.magnet`,
	mesh: 'wss://catalog.worldtree.network/mesh/v1'
} as const;

export const ARCHIVE = 'https://archive.org';

/**
 * Announce URLs on an Archive item torrent, in the order an item magnet lists them.
 * The Archive seeds by webseed; these trackers are the Archive's, not ours.
 */
export const ARCHIVE_TRACKERS = [
	'http://bt1.archive.org:6969/announce',
	'http://bt2.archive.org:6969/announce'
] as const;

/** `url-list` webseed the Archive puts on item torrents. The trailing slash is part of it. */
export const ARCHIVE_WEBSEED = `${ARCHIVE}/download/`;

/**
 * How many ranked matches a search can page through (the catalog's
 * `--search-max-depth` default). Past it the catalog answers with exact
 * totals and no records.
 */
export const RANKED_DEPTH = 10_000;
