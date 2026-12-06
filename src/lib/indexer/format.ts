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

/** The magnet a Torznab result carries: btih, display name, then trackers in order. */
export function magnetUri(infohash: string, title: string, trackers: string[] = []): string {
	const parts = [`xt=urn:btih:${infohash}`, `dn=${encodeURIComponent(title)}`];
	for (const t of trackers) parts.push(`tr=${encodeURIComponent(t)}`);
	return `magnet:?${parts.join('&')}`;
}

export const INFOHASH_RE = /^[0-9a-f]{40}$/i;
