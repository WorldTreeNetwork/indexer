import { render } from 'vitest-browser-svelte';
import { afterEach, expect, it, vi } from 'vitest';
import SearchPage from './+page.svelte';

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
				screen.getByText(name === 'depth' ? /Only the first/ : 'Nothing in the catalogue matches.')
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
