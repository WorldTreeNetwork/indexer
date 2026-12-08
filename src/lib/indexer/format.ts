import { ARCHIVE_TRACKERS, ARCHIVE_WEBSEED } from './config.ts';

/** Bytes in binary units, the way the index reports sizes. */
export function formatBytes(bytes: number): string {
	if (!Number.isFinite(bytes) || bytes < 0) return '—';
	const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB', 'PiB'];
	let value = bytes;
	let unit = 0;
	while (value >= 1024 && unit < units.length - 1) {
		value /= 1024;
		unit += 1;
	}
	const digits = unit === 0 || value >= 100 ? 0 : value >= 10 ? 1 : 2;
	return `${value.toFixed(digits)} ${units[unit]}`;
}

/** h:mm:ss or m:ss. */
export function formatDuration(seconds: number): string {
	const s = Math.max(0, Math.round(seconds));
	const h = Math.floor(s / 3600);
	const m = Math.floor((s % 3600) / 60);
	const r = s % 60;
	const pad = (n: number) => n.toString().padStart(2, '0');
	return h > 0 ? `${h}:${pad(m)}:${pad(r)}` : `${m}:${pad(r)}`;
}

/** 129357278 → 129,357,278 */
export function formatCount(n: number): string {
	return n.toLocaleString('en-US');
}

/** Middle-truncated hash for display; the full value stays in the title and copy. */
export function shortHash(hex: string, keep = 8): string {
	return hex.length <= keep * 2 + 1 ? hex : `${hex.slice(0, keep)}…${hex.slice(-keep)}`;
}

/**
 * The .torrent the Archive publishes for an item.
 * `https://archive.org/download/<identifier>/<identifier>_archive.torrent`
 */
export function archiveTorrentUrl(identifier: string): string {
	const id = encodeURIComponent(identifier);
	return `${ARCHIVE_WEBSEED}${id}/${id}_archive.torrent`;
}

/**
 * Magnet for one Archive item, in this order: `xt`, `dn`, the two Archive
 * trackers, `ws` (the Archive webseed), `xs` (the .torrent URL).
 * A webseed cannot supply torrent metadata, so clients that find no peer
 * still need the .torrent. Values are percent-encoded.
 */
export function magnetUri(infohash: string, title: string, identifier: string): string {
	const parts = [
		`xt=urn:btih:${infohash}`,
		`dn=${encodeURIComponent(title)}`,
		...ARCHIVE_TRACKERS.map((tracker) => `tr=${encodeURIComponent(tracker)}`),
		`ws=${encodeURIComponent(ARCHIVE_WEBSEED)}`,
		`xs=${encodeURIComponent(archiveTorrentUrl(identifier))}`
	];
	return `magnet:?${parts.join('&')}`;
}

export const INFOHASH_RE = /^[0-9a-f]{40}$/i;
