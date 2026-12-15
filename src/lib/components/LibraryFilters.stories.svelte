<script module lang="ts">
	import { expect, fn } from 'storybook/test';
	import preview from '../../../.storybook/preview';
	import LibraryFilters from './LibraryFilters.svelte';
	import type { LibraryFacets } from '#lib/indexer/catalog.ts';
	const { Story } = preview.meta({ component: LibraryFilters });
	const query = {
		q: 'astronomy',
		page: 4,
		perPage: 25,
		identity: 'old',
		year: '1900-1999',
		language: 'en'
	};
	const onapply = fn();
	const scope = { type: null, year: null, languages: [] };
	const facets: LibraryFacets = {
		limit: 1000000,
		language: {
			scope,
			strong_total: 0,
			weak_total: 0,
			unknown: 0,
			values: [{ code: 'en', count: 0 }]
		},
		year: {
			scope,
			strong_total: 3,
			weak_total: 1,
			unknown: 2,
			min: 1900,
			max: 1999,
			buckets: [{ min: 1900, max: 1909, count: 2 }]
		}
	};
</script>

<!-- Applying filters resets the page and identity. -->
<Story
	name="Combined filters"
	args={{ query, facets, onapply }}
	play={async ({ canvas, userEvent }) => {
		await userEvent.click(canvas.getByRole('button', { name: 'Apply filters' }));
		await expect(onapply).toHaveBeenCalledWith({ ...query, page: 1, identity: undefined });
		await expect(canvas.getByRole('link', { name: 'Clear filters' })).toHaveAttribute(
			'href',
			'/search/?q=astronomy'
		);
	}}
/>
<!-- Zero counts and unknown metadata have distinct meanings. -->
<Story name="Zero and unknown counts" args={{ query, facets, onapply: fn() }} />
<!-- Optional counts do not block manual inputs. -->
<Story
	name="Unavailable counts"
	args={{ query, facets: { limit: 1, language: null, year: null }, onapply: fn() }}
/>
<Story name="Missing counts" args={{ query, onapply: fn() }} />
<Story name="Loading counts" args={{ query, loading: true, onapply: fn() }} />
<Story name="Library outage" args={{ query, unavailable: true, onapply: fn() }} />
<!-- Queryless browse has no metadata filters. -->
<Story
	name="Blank browse"
	args={{ query: { ...query, q: '' }, onapply: fn() }}
	play={async ({ canvas }) => {
		await expect(canvas.getByRole('button', { name: 'Apply filters' })).toBeDisabled();
	}}
/>
<Story name="Title retry" args={{ query: { ...query, mode: 'title' }, onapply: fn() }} />
<!-- Invalid input is explained inline without navigating. -->
<Story
	name="Invalid range"
	args={{ query, onapply: fn() }}
	play={async ({ canvas, userEvent }) => {
		await userEvent.clear(canvas.getByLabelText('Year or range'));
		await userEvent.type(canvas.getByLabelText('Year or range'), '2000-1900');
		await userEvent.click(canvas.getByRole('button', { name: 'Apply filters' }));
		await expect(canvas.getByRole('alert')).toHaveTextContent('first no later than the last');
	}}
/>
