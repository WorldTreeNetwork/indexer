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
	announceHttp: `${PUBLIC_ORIGIN}/announce`,
	announceUdp: 'udp://catalog.worldtree.network:6969/announce',
	indexTorrent: `${PUBLIC_ORIGIN}/index.torrent`,
	indexMagnet: `${PUBLIC_ORIGIN}/index.magnet`,
	mesh: 'wss://catalog.worldtree.network/mesh/v1'
} as const;

/** Trackers a magnet carries, in order. */
export const TRACKERS = [ENDPOINTS.announceUdp, ENDPOINTS.announceHttp];

export const ARCHIVE = 'https://archive.org';

/**
 * How many ranked matches a search can page through (the catalog's
 * `--search-max-depth` default). Past it the catalog answers with exact
 * totals and no records.
 */
export const RANKED_DEPTH = 10_000;
