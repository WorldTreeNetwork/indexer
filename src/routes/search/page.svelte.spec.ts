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
