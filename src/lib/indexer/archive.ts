/**
 * What the catalog does not hold: an item's description, creator, files and
 * collection members come from archive.org's public APIs (CORS open), and
 * the media itself streams from archive.org.
 */
import { ARCHIVE } from './config.ts';
import type { IndexRecord, ItemDetail, ItemFile, Mediatype } from './types.ts';

type Fetch = typeof fetch;

interface MetadataJson {
	is_dark?: boolean;
	metadata?: Record<string, string | string[] | undefined>;
	files?: {
		name: string;
		source?: string;
		format?: string;
		size?: string;
		length?: string;
		title?: string;
		original?: string;
	}[];
}

/** What the viewers need beyond `ItemDetail`. */
export interface ArchiveExtras {
	/** Scanned page count, for the book reader. */
	pages?: number;
	/** Lending-library or dark: pages and files cannot be fetched directly. */
	restricted: boolean;
	/** archive.org has no such item, or has withdrawn it. */
	missing: boolean;
}

const one = (v: string | string[] | undefined) => (Array.isArray(v) ? v.join('; ') : v);

/** "370.2" seconds or "06:10" / "1:02:03" → seconds. */
export function parseLength(v: string | undefined): number | undefined {
	if (!v) return undefined;
	if (v.includes(':')) {
		const parts = v.split(':').map(Number);
		if (parts.some((n) => !Number.isFinite(n))) return undefined;
		return parts.reduce((s, n) => s * 60 + n, 0);
	}
	const n = Number(v);
	return Number.isFinite(n) ? n : undefined;
}

/** archive.org descriptions are HTML; the site shows them as text. */
export function htmlToText(html: string): string {
	const withBreaks = html.replace(/<br\s*\/?>/gi, '\n').replace(/<\/p>/gi, '\n\n');
	if (typeof DOMParser === 'undefined') return withBreaks.replace(/<[^>]*>/g, '').trim();
	const doc = new DOMParser().parseFromString(withBreaks, 'text/html');
	return (doc.body.textContent ?? '').replace(/\n{3,}/g, '\n\n').trim();
}

/** Direct link to one file of an item. */
export function fileUrl(identifier: string, name: string): string {
	const path = name.split('/').map(encodeURIComponent).join('/');
	return `${ARCHIVE}/download/${encodeURIComponent(identifier)}/${path}`;
}

/** A scanned page image (n is 0-based), resized to `width`. */
export function pageUrl(identifier: string, n: number, width = 800): string {
	return `${ARCHIVE}/download/${encodeURIComponent(identifier)}/page/n${n}_w${width}.jpg`;
}

/** The item's tile image. */
export function thumbUrl(identifier: string): string {
	return `${ARCHIVE}/services/img/${encodeURIComponent(identifier)}`;
}

export function itemPageUrl(identifier: string): string {
	return `${ARCHIVE}/details/${encodeURIComponent(identifier)}`;
}

/** The catalog record joined with archive.org's metadata. */
export async function getDetail(
	record: IndexRecord,
	f: Fetch = fetch
): Promise<{ detail: ItemDetail; extras: ArchiveExtras }> {
	let j: MetadataJson = {};
	try {
		const r = await f(`${ARCHIVE}/metadata/${encodeURIComponent(record.identifier)}`);
		if (r.ok) j = (await r.json()) as MetadataJson;
	} catch {
		// archive.org unreachable: show the catalog's record alone.
	}
	const m = j.metadata ?? {};
	const files: ItemFile[] = (j.files ?? [])
		.filter((x) => x.format && !x.name.endsWith('_files.xml'))
		.map((x) => ({
			name: x.name,
			format: x.format ?? '',
			size: Number(x.size ?? 0),
			length: parseLength(x.length),
			title: x.title,
			original: x.source === 'derivative' ? x.original : undefined
		}));
	const formats = new Set(files.map((x) => x.format));
	const restricted =
		Boolean(j.is_dark) ||
		formats.has('ACS Encrypted PDF') ||
		formats.has('LCP Encrypted EPUB') ||
		one(m['access-restricted-item']) === 'true';
	const pages = Number(one(m.imagecount));
	return {
		detail: {
			...record,
			description: htmlToText(one(m.description) ?? ''),
			creator: one(m.creator),
			date: one(m.date),
			language: one(m.language),
			files
		},
		extras: {
			pages: Number.isFinite(pages) && pages > 0 ? pages : undefined,
			restricted,
			missing: !j.metadata
		}
	};
}

/** A few members of a collection, from archive.org's search. */
export async function getMembers(
	collection: string,
	rows = 24,
	f: Fetch = fetch
): Promise<{ members: IndexRecord[]; total: number }> {
	const p = new URLSearchParams({
		q: `collection:${collection}`,
		rows: String(rows),
		output: 'json'
	});
	for (const fl of ['identifier', 'title', 'mediatype']) p.append('fl[]', fl);
	try {
		const r = await f(`${ARCHIVE}/advancedsearch.php?${p}`);
		if (!r.ok) return { members: [], total: 0 };
		const j = (await r.json()) as {
			response?: {
				numFound: number;
				docs: { identifier: string; title?: string; mediatype?: string }[];
			};
		};
		const docs = j.response?.docs ?? [];
		return {
			total: j.response?.numFound ?? docs.length,
			members: docs.map((d) => ({
				identifier: d.identifier,
				title: d.title ?? d.identifier,
				mediatype: (d.mediatype ?? '') as Mediatype,
				infohash: '',
				size: 0,
				collections: [collection]
			}))
		};
	} catch {
		return { members: [], total: 0 };
	}
}
