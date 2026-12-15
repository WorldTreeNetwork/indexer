import wireFixture from '../../../openspec/changes/add-library-filters/example-response.json';
import { expect, it, vi } from 'vitest';
import { search } from './catalog.ts';
import { parseSearch, searchQueryString } from './search-url.ts';

const library = {
	policy: 'library-ranking/1',
	generation: 'g1',
	page_identity: 'library-ranking/1:g1',
	source_generation: 1,
	strong_total: 2,
	weak_total: 1,
	filters: { type: 'audio', year: null, languages: [] },
	context: []
};
const answer = {
	mode: 'library',
	library,
	records: [],
	total: 3,
	counts: { audio: 3 },
	ranked: true,
	total_is_lower_bound: false,
	truncated: null
};
const query = { q: 'alice owl', page: 2, perPage: 25, identity: library.page_identity };
it('requests explicit library and preserves identity without inventing All counts', async () => {
	const f = vi.fn<typeof fetch>().mockResolvedValue(Response.json(answer));
	const result = await search(query, f);
	const url = new URL(f.mock.calls[0][0] as string, 'https://example.org');
	expect(url.searchParams.get('mode')).toBe('library');
	expect(url.searchParams.get('identity')).toBe(library.page_identity);
	expect(url.searchParams.get('offset')).toBe('25');
	expect(result.library).toEqual(library);
	expect(result.counts.all).toBeUndefined();
	expect(result.total).toBe(3);
});
it('rejects old servers ignoring mode instead of silently showing title results', async () => {
	await expect(
		search(
			query,
			vi.fn<typeof fetch>().mockResolvedValue(Response.json({ ...answer, mode: undefined }))
		)
	).rejects.toThrow(/does not support library/);
});
it('keeps outage distinct from an empty answer', async () => {
	await expect(
		search(
			query,
			vi
				.fn<typeof fetch>()
				.mockResolvedValue(Response.json({ error: 'library_unavailable' }, { status: 503 }))
		)
	).rejects.toThrow('library_unavailable');
});
it('title retry drops identity and starts at offset zero', async () => {
	const retry = parseSearch(new URLSearchParams('q=alice&mode=title&year=1979&language=en'));
	const f = vi
		.fn<typeof fetch>()
		.mockResolvedValue(Response.json({ ...answer, library: undefined, mode: undefined }));
	await search(retry, f);
	const url = new URL(f.mock.calls[0][0] as string, 'https://example.org');
	expect(url.searchParams.get('offset')).toBe('0');
	for (const key of ['mode', 'identity', 'year', 'language'])
		expect(url.searchParams.has(key)).toBe(false);
	expect(searchQueryString({ ...query, mode: 'title', page: 1 })).not.toContain('identity');
});
it('retains identity through page URLs and ignores it on page one', () => {
	expect(searchQueryString(query)).toContain('identity=');
	expect(searchQueryString({ ...query, page: 1 })).not.toContain('identity=');
});
it('preserves generation mismatch discriminator without fabricated rows', async () => {
	const result = await search(
		query,
		vi
			.fn<typeof fetch>()
			.mockResolvedValue(Response.json({ ...answer, truncated: 'generation', total: 0 }))
	);
	expect(result.truncated).toBe('generation');
	expect(result.records).toEqual([]);
});

for (const filters of [
	{ year: '1900-1999' },
	{ language: 'en' },
	{ year: '-1999', language: 'en,ar' }
]) {
	it(`sends library constraints ${JSON.stringify(filters)} and requests optional distributions`, async () => {
		const f = vi.fn<typeof fetch>().mockResolvedValue(Response.json(answer));
		await search({ ...query, ...filters }, f);
		const url = new URL(f.mock.calls[0][0] as string, 'https://example.org');
		expect(url.searchParams.get('facets')).toBe('language,year');
		for (const [key, value] of Object.entries(filters))
			expect(url.searchParams.get(key)).toBe(value);
	});
}
it('never sends metadata filters or facets on queryless browse or title retry', async () => {
	for (const extra of [{ q: '!!!' }, { mode: 'title' as const }]) {
		const f = vi.fn<typeof fetch>().mockResolvedValue(Response.json(answer));
		await search({ ...query, year: '1979', language: 'en', ...extra }, f);
		const url = new URL(f.mock.calls[0][0] as string, 'https://example.org');
		for (const key of ['year', 'language', 'facets']) expect(url.searchParams.has(key)).toBe(false);
	}
});

it('reads the .7 signed response and .9 scope-specific facet fixture without merging context into records', async () => {
	const result = await search(
		{ ...query, year: '1979', language: 'en' },
		vi.fn<typeof fetch>().mockResolvedValue(Response.json(wireFixture))
	);
	expect(result.library?.facets?.language?.values).toEqual([
		{ code: 'en', count: 2 },
		{ code: 'ar', count: 0 }
	]);
	expect(result.library?.facets?.year?.scope.year).toBeNull();
	expect(result.records[0]).not.toHaveProperty('creators');
	expect(result.counts.all).toBeUndefined();
});
