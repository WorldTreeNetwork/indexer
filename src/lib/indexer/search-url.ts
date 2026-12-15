import { resolve } from '$app/paths';
import type { ResolvedPathname } from '$app/types';
import { mediatypeBySlug } from './mediatypes.ts';
import type { Mediatype, SearchQuery, SearchSort } from './types.ts';

export const PER_PAGE_CHOICES = [10, 25, 50, 100] as const;
export const DEFAULT_PER_PAGE = 25;

/** Read a search from the URL: q, type, page, per, sort. Bad values fall back to defaults. */
export function parseSearch(params: Pick<URLSearchParams, 'get'>): SearchQuery {
	const type = params.get('type') ?? 'all';
	const mediatype: Mediatype | 'all' =
		type === 'all' ? 'all' : (mediatypeBySlug(type)?.id ?? 'all');
	const page = Number.parseInt(params.get('page') ?? '1', 10);
	const per = Number.parseInt(params.get('per') ?? String(DEFAULT_PER_PAGE), 10);
	return {
		q: params.get('q') ?? '',
		mode: params.get('mode') === 'title' ? 'title' : undefined,
		identity: params.get('identity') || undefined,
		mediatype,
		page: Number.isFinite(page) && page > 0 ? page : 1,
		perPage: (PER_PAGE_CHOICES as readonly number[]).includes(per) ? per : DEFAULT_PER_PAGE,
		sort: (params.get('sort') as SearchSort | null) === 'identifier' ? 'identifier' : 'relevance'
	};
}

/** The query string for a search; defaults are left out so URLs stay short. */
export function searchQueryString(query: Partial<SearchQuery>): string {
	const p = new URLSearchParams();
	if (query.q) p.set('q', query.q);
	if (query.mode === 'title') p.set('mode', 'title');
	if (query.identity && (query.page ?? 1) > 1 && query.mode !== 'title')
		p.set('identity', query.identity);
	if (query.mediatype !== undefined && query.mediatype !== 'all') {
		p.set('type', query.mediatype === '' ? 'unclassified' : query.mediatype);
	}
	if (query.page && query.page > 1) p.set('page', String(query.page));
	if (query.perPage && query.perPage !== DEFAULT_PER_PAGE) p.set('per', String(query.perPage));
	if (query.sort === 'identifier') p.set('sort', 'identifier');
	const s = p.toString();
	return s ? `?${s}` : '';
}

/** A link to a search, base path included. */
export function searchHref(query: Partial<SearchQuery>): ResolvedPathname {
	return (resolve('/search') + '/' + searchQueryString(query)) as ResolvedPathname;
}

/** A link to an item's page, base path included. The identifier travels in the query. */
export function itemHref(identifier: string): ResolvedPathname {
	return `${resolve('/item')}/?id=${encodeURIComponent(identifier)}` as ResolvedPathname;
}
