import { describe, expect, it } from 'vitest';
import { filterError, withFilters, parseSearch, searchQueryString } from './search-url.ts';

describe('sort in the search URL', () => {
	it('defaults to relevance and leaves it out of the URL', () => {
		expect(parseSearch(new URLSearchParams('q=shadow')).sort).toBe('relevance');
		expect(searchQueryString({ q: 'shadow', sort: 'relevance' })).toBe('?q=shadow');
	});

	it('round-trips identifier', () => {
		const qs = searchQueryString({ q: 'shadow', sort: 'identifier' });
		expect(qs).toBe('?q=shadow&sort=identifier');
		expect(parseSearch(new URLSearchParams(qs)).sort).toBe('identifier');
	});

	it('falls back to relevance for anything else', () => {
		expect(parseSearch(new URLSearchParams('q=a&sort=bogus')).sort).toBe('relevance');
	});
});

it('round trips filters through shared URLs and omits them for title and blank browse', () => {
	const query = {
		q: 'astronomy',
		year: '1900-1999',
		language: 'en,ar',
		page: 2,
		perPage: 25,
		identity: 'p:g'
	};
	expect(parseSearch(new URLSearchParams(searchQueryString(query)))).toMatchObject(query);
	expect(searchQueryString({ ...query, mode: 'title' })).not.toContain('year=');
	expect(searchQueryString({ ...query, q: '!!!' })).not.toContain('language=');
	expect(searchQueryString({ ...query, year: ' ', language: ' ' })).not.toContain('year=');
});

it('accepts inclusive and open year ranges and rejects invalid bounds', () => {
	for (const year of ['1', '9999', '1900-1999', '1900-', '-1999'])
		expect(filterError(year, 'en,ar')).toBeUndefined();
	for (const year of ['0', '10000', '2000-1900', '-', '1999-0'])
		expect(filterError(year, '')).toBeDefined();
	expect(filterError('', Array(33).fill('en').join(','))).toBeDefined();
	expect(withFilters({ q: 'astronomy', page: 4, perPage: 25, identity: 'p:g' }, ' ', 'EN')).toEqual(
		{ q: 'astronomy', page: 1, perPage: 25, identity: undefined, year: undefined, language: 'en' }
	);
});
