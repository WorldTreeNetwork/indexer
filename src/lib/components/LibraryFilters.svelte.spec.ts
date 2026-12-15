import { render } from 'vitest-browser-svelte';
import { expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import LibraryFilters from './LibraryFilters.svelte';

it('combines, resets and clears filters without requiring facet counts', async () => {
	const onapply = vi.fn();
	const query = { q: 'astronomy', page: 5, perPage: 25, identity: 'old' };
	const screen = await render(LibraryFilters, { query, onapply });
	await screen.getByLabelText('Language codes').fill('en,ar');
	await screen.getByLabelText('Year or range').fill('1900-1999');
	await screen.getByRole('button', { name: 'Apply filters' }).click();
	expect(onapply).toHaveBeenCalledWith({
		...query,
		page: 1,
		identity: undefined,
		language: 'en,ar',
		year: '1900-1999'
	});
	await screen.getByText('Filter distributions', { exact: true }).click();
	await expect.element(screen.getByText(/Language counts unavailable/)).toBeVisible();
	await expect.element(screen.getByText(/Year counts unavailable/)).toBeVisible();
});
it('rejects reversed ranges and language aliases accessibly', async () => {
	const onapply = vi.fn();
	const screen = await render(LibraryFilters, {
		query: { q: 'astronomy', page: 1, perPage: 25 },
		onapply
	});
	await screen.getByLabelText('Year or range').fill('2000-1900');
	await screen.getByRole('button', { name: 'Apply filters' }).click();
	await expect
		.element(screen.getByRole('alert'))
		.toHaveTextContent('Years must be within 1–9999, with the first no later than the last.');
	await screen.getByLabelText('Year or range').fill('');
	await screen.getByLabelText('Language codes').fill('English');
	await screen.getByRole('button', { name: 'Apply filters' }).click();
	await expect
		.element(screen.getByRole('alert'))
		.toHaveTextContent(
			'Enter up to 32 two-letter language codes, separated by commas (for example en,ar).'
		);
	expect(onapply).not.toHaveBeenCalled();
});
it('disables apply on punctuation-only browse and still offers clear', async () => {
	const screen = await render(LibraryFilters, {
		query: { q: '!!!', page: 2, perPage: 25, year: '1979' },
		onapply: vi.fn()
	});
	await expect.element(screen.getByRole('button', { name: 'Apply filters' })).toBeDisabled();
	await expect
		.element(screen.getByRole('link', { name: 'Clear filters' }))
		.toHaveAttribute('href', '/search/?q=%21%21%21');
	expect(page).toBeDefined();
});

it('keeps zero and unknown metadata counts distinct from unavailable dimensions', async () => {
	const scope = { type: null, year: null, languages: [] };
	const screen = await render(LibraryFilters, {
		query: { q: 'astronomy', page: 1, perPage: 25 },
		onapply: vi.fn(),
		facets: {
			limit: 10,
			language: {
				scope,
				strong_total: 0,
				weak_total: 0,
				unknown: 0,
				values: [{ code: 'en', count: 0 }]
			},
			year: { scope, strong_total: 2, weak_total: 0, unknown: 2, min: null, max: null, buckets: [] }
		}
	});
	await screen.getByText('Filter distributions', { exact: true }).click();
	await expect.element(screen.getByText('en: 0', { exact: true })).toBeVisible();
	await expect
		.element(screen.getByText('2 matches in this scope · 2 with unknown year', { exact: true }))
		.toBeVisible();
	await expect.element(screen.getByText(/Language counts unavailable/)).not.toBeInTheDocument();
});
