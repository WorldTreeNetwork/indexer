import { render } from 'vitest-browser-svelte';
import { afterEach, expect, it, vi } from 'vitest';
import SearchPage from './+page.svelte';

const navigate = vi.hoisted(() => vi.fn());
vi.mock('$app/navigation', () => ({ goto: navigate }));
const state = vi.hoisted(() => ({ url: new URL('http://localhost/search/') }));
vi.mock('$app/state', () => ({ page: state }));
afterEach(() => vi.restoreAllMocks());

it('keeps the unfiltered empty search prompt without fetching', async () => {
	state.url = new URL('http://localhost/search/');
	const fetcher = vi.spyOn(globalThis, 'fetch');
	const screen = await render(SearchPage);
	await expect.element(screen.getByRole('heading', { name: 'Search the catalogue' })).toBeVisible();
	expect(fetcher).not.toHaveBeenCalled();
});

it('fetches a selected hall and renders its edition page', async () => {
	state.url = new URL('http://localhost/search/?type=texts');
	const fetcher = vi.spyOn(globalThis, 'fetch').mockResolvedValue(
		new Response(
			JSON.stringify({
				mode: 'library',
				library: null,
				records: [
					{
						identifier: 'hall-book',
						title: 'A hall book',
						mediatype: 'texts',
						infohash: 'ab'.repeat(20),
						size: 42,
						collections: []
					}
				],
				total: 30,
				counts: { texts: 30 },
				total_is_lower_bound: false,
				ranked: false,
				search_sequence: 2
			}),
			{ status: 200 }
		)
	);
	const screen = await render(SearchPage);
	await expect
		.element(screen.getByRole('link', { name: 'A hall book', exact: true }))
		.toBeVisible();
	expect(fetcher.mock.calls[0][0] as string).toContain('type=texts');
	await expect.element(screen.getByText('Newest catalogue edition first.')).toBeVisible();
	await expect
		.element(screen.getByRole('link', { name: 'Next ›' }))
		.toHaveAttribute('href', '/search/?type=texts&page=2');
	await expect
		.element(screen.getByText(/The relevance index is not ready/))
		.not.toBeInTheDocument();
});

async function miss(params: string, response: Record<string, unknown> = {}) {
	state.url = new URL(`http://localhost/search/?${params}`);
	vi.spyOn(globalThis, 'fetch').mockResolvedValue(
		new Response(
			JSON.stringify({
				mode: 'library',
				library: null,
				records: [],
				total: 0,
				counts: {},
				ranked: true,
				total_is_lower_bound: false,
				...response
			})
		)
	);
	return render(SearchPage);
}

it('offers one drop-one-word link per word, retaining hall, sort and page size but resetting page', async () => {
	const screen = await miss('q=foo+bar+baz&type=texts&page=3&per=50&sort=identifier');
	const nav = screen.getByRole('navigation', { name: 'Try fewer words' });
	await expect.element(nav).toBeVisible();
	for (const q of ['bar baz', 'foo baz', 'foo bar']) {
		await expect
			.element(nav.getByRole('link', { name: q, exact: true }))
			.toHaveAttribute(
				'href',
				`/search/?q=${q.replaceAll(' ', '+')}&type=texts&per=50&sort=identifier`
			);
	}
});

for (const [name, params, response] of [
	['one word', 'q=foo', {}],
	['hall browse', 'type=texts', {}],
	['punctuation', 'q=foo+!!!', {}],
	['busy', 'q=foo+bar', { truncated: 'busy' }],
	['budget', 'q=foo+bar', { truncated: 'budget' }],
	['depth', 'q=foo+bar', { total: 50000, truncated: 'depth' }],
	['partial window', 'q=foo+bar', { truncated: 'window', total_is_lower_bound: true }],
	['out of range page', 'q=foo+bar&page=9', { total: 3 }],
	['exact lookup', 'q=foo+bar', { exact: 'identifier' }]
] as const) {
	it(`does not offer fewer words for ${name}`, async () => {
		const screen = await miss(params, response);
		await expect
			.element(
				screen.getByText(
					name === 'depth'
						? /Only the first/
						: name === 'busy'
							? /catalogue is busy/
							: name === 'budget'
								? /reads too much/
								: name === 'partial window'
									? /Search\s+incomplete/
									: 'Nothing in the catalogue matches.'
				)
			)
			.toBeVisible();
		await expect
			.element(screen.getByRole('navigation', { name: 'Try fewer words' }))
			.not.toBeInTheDocument();
	});
}

it('does not offer fewer words while loading or after a failed request', async () => {
	state.url = new URL('http://localhost/search/?q=foo+bar');
	let reject!: (reason: Error) => void;
	vi.spyOn(globalThis, 'fetch').mockImplementation(
		() =>
			new Promise((_, fail) => {
				reject = fail;
			})
	);
	const screen = await render(SearchPage);
	await expect.element(screen.getByText('Searching the catalogue…')).toBeVisible();
	await expect
		.element(screen.getByRole('navigation', { name: 'Try fewer words' }))
		.not.toBeInTheDocument();
	reject(new Error('offline'));
	await expect.element(screen.getByText('The catalogue did not answer.')).toBeVisible();
	await expect
		.element(screen.getByRole('navigation', { name: 'Try fewer words' }))
		.not.toBeInTheDocument();
});

it('shows author/title editions as safe unsigned context and pages with identity', async () => {
	state.url = new URL('http://localhost/search/?q=alice+owl');
	const record = {
		identifier: 'owl-1979',
		title: 'Owl dusk',
		infohash: 'ab'.repeat(20),
		size: 42,
		mediatype: 'texts',
		collections: []
	};
	const fetcher = vi.spyOn(globalThis, 'fetch').mockResolvedValue(
		Response.json({
			mode: 'library',
			records: [record],
			total: 30,
			counts: { texts: 30 },
			ranked: true,
			total_is_lower_bound: false,
			library: {
				policy: 'p',
				generation: 'g',
				page_identity: 'p:g',
				context: [
					{
						identifier: record.identifier,
						creators: ['<b>Alice</b>'],
						year: 1979,
						languages: ['en'],
						metadata: 'bound',
						tier: 'weak',
						matched: [
							{ term: 'alice', fields: ['creator'] },
							{ term: 'owl', fields: [] }
						]
					}
				]
			}
		})
	);
	const screen = await render(SearchPage);
	await expect
		.element(screen.getByRole('link', { name: 'Owl dusk', exact: true }))
		.toHaveAttribute('href', '/item/?id=owl-1979');
	await expect.element(screen.getByText(/<b>Alice<\/b>.*1979.*en/)).toBeVisible();
	await expect.element(screen.getByText(/Weaker match/)).toBeVisible();
	await expect
		.element(screen.getByRole('link', { name: 'Next ›' }))
		.toHaveAttribute('href', '/search/?q=alice+owl&identity=p%3Ag&page=2');
	expect(fetcher).toHaveBeenCalledTimes(1);
	expect(fetcher.mock.calls[0][0] as string).toContain('mode=library');
	await expect
		.element(
			screen
				.getByRole('navigation', { name: 'Media type' })
				.getByRole('link', { name: 'Audio', exact: true })
		)
		.toBeInTheDocument();
});
it('offers explicit title retry on library outage without false empty results', async () => {
	state.url = new URL('http://localhost/search/?q=alice+owl&page=3&identity=old');
	vi.spyOn(globalThis, 'fetch').mockResolvedValue(
		Response.json({ error: 'library_unavailable' }, { status: 503 })
	);
	const screen = await render(SearchPage);
	await expect
		.element(screen.getByRole('link', { name: 'Retry title search' }))
		.toHaveAttribute('href', '/search/?q=alice+owl&mode=title');
	await expect
		.element(screen.getByText('Nothing in the catalogue matches.'))
		.not.toBeInTheDocument();
});

it('discards a changed generation and restarts page one', async () => {
	state.url = new URL('http://localhost/search/?q=alice&page=2&identity=old');
	vi.spyOn(globalThis, 'fetch').mockResolvedValue(
		Response.json({
			mode: 'library',
			library: { policy: 'p', generation: 'new', page_identity: 'p:new', context: [] },
			records: [],
			total: 0,
			counts: {},
			ranked: true,
			truncated: 'generation'
		})
	);
	const screen = await render(SearchPage);
	await expect
		.element(screen.getByRole('status'))
		.toHaveTextContent('The library changed. Restarted from the first page.');
	expect(navigate).toHaveBeenCalledWith('/search/?q=alice', { replaceState: true });
});

it('restores shared filters on an empty response and offers clearing without destination totals', async () => {
	state.url = new URL(
		'http://localhost/search/?q=astronomy&language=en&year=1900-1999&page=3&identity=old'
	);
	const f = vi
		.spyOn(globalThis, 'fetch')
		.mockResolvedValue(
			Response.json({
				mode: 'library',
				library: {
					policy: 'p',
					generation: 'g',
					page_identity: 'old',
					context: [],
					facets: { limit: 1, language: null, year: null }
				},
				records: [],
				total: 0,
				counts: {},
				ranked: true,
				total_is_lower_bound: false
			})
		);
	const screen = await render(SearchPage);
	await expect.element(screen.getByText('Nothing in the catalogue matches.')).toBeVisible();
	await expect.element(screen.getByLabelText('Language codes')).toHaveValue('en');
	await expect.element(screen.getByLabelText('Year or range')).toHaveValue('1900-1999');
	await expect
		.element(screen.getByRole('link', { name: 'Clear filters' }))
		.toHaveAttribute('href', '/search/?q=astronomy');
	expect(f.mock.calls[0][0] as string).toContain('language=en');
	expect(f.mock.calls[0][0] as string).toContain('year=1900-1999');
	const nav = screen.getByRole('navigation', { name: 'Media type' });
	await expect
		.element(nav.getByRole('link', { name: 'Audio', exact: true }))
		.toHaveAttribute('href', '/search/?q=astronomy&year=1900-1999&language=en&type=audio');
});
it('explains exact bypass with selected filters and keeps title retry honest', async () => {
	state.url = new URL('http://localhost/search/?q=an-id&year=1979&language=en');
	vi.spyOn(globalThis, 'fetch').mockResolvedValue(
		Response.json({
			mode: 'library',
			library: null,
			records: [],
			total: 0,
			counts: {},
			ranked: false,
			exact: 'identifier'
		})
	);
	const screen = await render(SearchPage);
	await expect.element(screen.getByText(/Exact lookup uses the signed record/)).toBeVisible();
	await expect
		.element(screen.getByRole('link', { name: 'Clear filters' }))
		.toHaveAttribute('href', '/search/?q=an-id');
});
