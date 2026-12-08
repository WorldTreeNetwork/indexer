import { describe, expect, it } from 'vitest';
import { parseSearch, searchQueryString } from './search-url.ts';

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
