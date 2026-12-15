<script module lang="ts">
	import { expect } from 'storybook/test';
	import preview from '../../../.storybook/preview';
	import Pagination from './Pagination.svelte';

	const { Story } = preview.meta({ component: Pagination });
</script>

<!-- First of several pages: no previous link. -->
<Story
	name="First page"
	args={{ query: { q: 'the shadow', mediatype: 'all', page: 1, perPage: 10 }, total: 35 }}
	play={async ({ canvas }) => {
		await expect(canvas.getByText('Next ›')).toHaveAttribute('href');
		await expect(canvas.getByText('‹ Prev')).toHaveAttribute('aria-disabled', 'true');
	}}
/>

<!-- Deep in a long list: gaps on both sides of the current page. -->
<Story
	name="Middle of many"
	args={{ query: { q: 'film', mediatype: 'movies', page: 12, perPage: 25 }, total: 2400 }}
/>

<!-- The total is a lower bound: the scan stopped counting. -->
<Story
	name="Lower-bound total"
	args={{
		query: { q: 'a', mediatype: 'all', page: 3, perPage: 100 },
		total: 10000,
		totalIsLowerBound: true
	}}
/>

<!-- A ranked search with exact totals: only the first 10,000 can be paged through. -->
<Story
	name="Ranked depth"
	args={{
		query: { q: 'the', mediatype: 'all', page: 400, perPage: 25 },
		total: 16000000,
		depth: 10000
	}}
	play={async ({ canvas }) => {
		await expect(canvas.getByText(/of 16,000,000/)).toBeVisible();
		await expect(canvas.getByText('Next ›')).toHaveAttribute('aria-disabled', 'true');
		await expect(canvas.getByText(/–10,000/)).toBeVisible();
	}}
/>

<!-- Everything fits on one page: no page links. -->
<Story
	name="Single page"
	args={{ query: { q: 'nosferatu', mediatype: 'all', page: 1, perPage: 25 }, total: 1 }}
/>

<!-- Paging retains filters and identity; changing page size resets the offset. -->
<Story
	name="Library filters"
	args={{
		query: {
			q: 'astronomy',
			page: 2,
			perPage: 25,
			year: '1900-1999',
			language: 'en',
			identity: 'policy:g'
		},
		total: 100
	}}
/>
<!-- Title mode survives a page-size form submission. -->
<Story
	name="Title retry"
	args={{ query: { q: 'astronomy', page: 1, perPage: 25, mode: 'title' }, total: 100 }}
/>
