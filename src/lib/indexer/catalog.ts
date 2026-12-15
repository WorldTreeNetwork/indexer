/**
 * The catalog's JSON API (index-server). Every call takes SvelteKit's `fetch`
 * when one is at hand, so loads stay deduplicated.
 */
import { CATALOG_URL } from './config.ts';
import type { IndexRecord, Mediatype, SearchQuery, SearchResult } from './types.ts';

type Fetch = typeof fetch;

export class CatalogError extends Error {
	constructor(
		message: string,
		readonly status: number
	) {
		super(message);
	}
}

async function getJson<T>(path: string, f: Fetch = fetch): Promise<T> {
	let r: Response;
	try {
		r = await f(`${CATALOG_URL}${path}`, { headers: { accept: 'application/json' } });
	} catch {
		throw new CatalogError('The catalog could not be reached.', 0);
	}
	if (!r.ok) {
		const body = (await r.json().catch(() => ({}))) as { error?: string };
		throw new CatalogError(body.error ?? `The catalog answered ${r.status}.`, r.status);
	}
	return (await r.json()) as T;
}

export interface LibraryContext {
	identifier: string;
	tier: 'strong' | 'weak';
	metadata: 'bound' | 'absent' | 'mismatch';
	creators: string[];
	creators_truncated: boolean;
	year: number | null;
	languages: string[];
	matched: { term: string; fields: string[] }[];
}

export interface FacetScope {
	scope: LibraryAnswer['filters'];
	strong_total: number;
	weak_total: number;
	unknown: number;
}
export interface LibraryFacets {
	limit: number;
	language?: (FacetScope & { values: { code: string; count: number }[] }) | null;
	year?:
		| (FacetScope & {
				min: number | null;
				max: number | null;
				buckets: { min: number; max: number; count: number }[];
		  })
		| null;
}
export interface LibraryAnswer {
	facets?: LibraryFacets | null;
	policy: string;
	generation: string;
	page_identity: string;
	source_generation: number;
	strong_total: number;
	weak_total: number;
	filters: { type: string | null; year: { min: number; max: number } | null; languages: string[] };
	context: LibraryContext[];
}

interface SearchJson {
	mode?: string;
	library?: LibraryAnswer | null;
	records: IndexRecord[];
	total: number;
	total_is_lower_bound: boolean;
	offset: number;
	limit: number;
	counts: Record<string, number>;
	exact: 'infohash' | 'identifier' | null;
	truncated: 'window' | 'budget' | 'busy' | 'depth' | 'generation' | null;
	/** True when the title index answered; false for the scan and exact lookups. */
	ranked?: boolean;
	/** The manifest sequence the ranking reflects. */
	search_sequence?: number | null;
}

export interface CatalogSearch extends SearchResult {
	library?: LibraryAnswer;
	/** Matches per mediatype (exact when ranked, else within the scanned window); key `all` is their sum. */
	counts: Record<string, number>;
	/**
	 * Why the answer may be incomplete: `window` (scan cut), `budget` or `busy`
	 * (refused), `depth` (the page is past the ranked depth; totals are exact).
	 */
	truncated?: 'window' | 'budget' | 'busy' | 'depth' | 'generation';
	/** Relevance order from the title index. False: catalogue order (scan or exact lookup). */
	ranked: boolean;
	/** The manifest sequence the index reflects. */
	searchSequence?: number;
}

/** `GET /v1/search`, paged the way the site pages. */
export async function search(query: SearchQuery, f?: Fetch): Promise<CatalogSearch> {
	const p = new URLSearchParams({
		q: query.q,
		offset: String((query.page - 1) * query.perPage),
		limit: String(query.perPage)
	});
	if (query.mediatype !== undefined && query.mediatype !== 'all') {
		p.set('type', query.mediatype === '' ? 'unclassified' : query.mediatype);
	}
	if (query.mode !== 'title') {
		p.set('mode', 'library');
		if (/[\p{L}\p{N}]/u.test(query.q)) {
			p.set('facets', 'language,year');
			if (query.year?.trim()) p.set('year', query.year.trim());
			if (query.language?.trim()) p.set('language', query.language.trim().toLowerCase());
		}
		if (query.identity && query.page > 1) p.set('identity', query.identity);
	}
	const j = await getJson<SearchJson>(`/v1/search?${p}`, f);
	if (query.mode !== 'title' && j.mode !== 'library') {
		throw new CatalogError(
			'This catalogue does not support library search. Retry title search.',
			503
		);
	}
	const counts: Record<string, number> = { ...j.counts };
	if (!j.library) counts.all = Object.values(j.counts).reduce((a, b) => a + b, 0);
	return {
		library: j.library ?? undefined,
		records: j.records,
		total: j.total,
		totalIsLowerBound: j.total_is_lower_bound,
		exact: j.exact ?? undefined,
		page: query.page,
		perPage: query.perPage,
		counts,
		truncated: j.truncated ?? undefined,
		ranked: j.ranked ?? false,
		searchSequence: j.search_sequence ?? undefined
	};
}

/** `GET /v1/items/{identifier}`; undefined when the catalog has no such item. */
export async function getRecord(identifier: string, f?: Fetch): Promise<IndexRecord | undefined> {
	try {
		return await getJson<IndexRecord>(`/v1/items/${encodeURIComponent(identifier)}`, f);
	} catch (e) {
		if (e instanceof CatalogError && e.status === 404) return undefined;
		throw e;
	}
}

interface CatalogJson {
	sequence: number;
	manifest: string;
	publisher: string;
	created_unix: number;
	chunk_size: number;
	entries: number;
	chunks: number;
	bytes: number;
	segments: { seq: number; first: string; last: string; entries: number; chunks: number }[];
}

export interface CatalogSummary {
	sequence: number;
	manifestId: string;
	publisherKey: string;
	signedAt: string;
	chunkSize: number;
	/** Segment entries summed: an upper bound on live records. */
	entries: number;
	chunks: number;
	bytes: number;
	segments: { seq: number; first: string; last: string; entries: number; chunks: number }[];
}

/** `GET /v1/catalog`: the served manifest. */
export async function getCatalog(f?: Fetch): Promise<CatalogSummary> {
	const j = await getJson<CatalogJson>('/v1/catalog', f);
	return {
		sequence: j.sequence,
		manifestId: j.manifest,
		publisherKey: j.publisher,
		signedAt: new Date(j.created_unix * 1000).toISOString(),
		chunkSize: j.chunk_size,
		entries: j.entries,
		chunks: j.chunks,
		bytes: j.bytes,
		segments: j.segments
	};
}

export type { Mediatype };

let summary: Promise<CatalogSummary> | undefined;

/** The catalog summary, fetched once per page load and shared. */
export function loadCatalog(): Promise<CatalogSummary> {
	summary ??= getCatalog().catch((e: unknown) => {
		summary = undefined; // let the next caller retry
		throw e;
	});
	return summary;
}

/** The register panel's view of the summary. */
export function toLedger(c: CatalogSummary): import('./types.ts').Ledger {
	return {
		sequence: c.sequence,
		manifestId: c.manifestId,
		signedAt: c.signedAt,
		publisherKey: c.publisherKey,
		records: c.entries,
		segments: c.segments.length,
		chunks: c.chunks,
		chunkSize: c.chunkSize,
		bytes: c.bytes
	};
}
