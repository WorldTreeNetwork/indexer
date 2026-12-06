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

<!-- The total is a lower bound: the index stopped counting. -->
<Story
	name="Lower-bound total"
	args={{
		query: { q: 'a', mediatype: 'all', page: 3, perPage: 100 },
		total: 10000,
		totalIsLowerBound: true
	}}
/>

<!-- Everything fits on one page: no page links. -->
<Story
	name="Single page"
	args={{ query: { q: 'nosferatu', mediatype: 'all', page: 1, perPage: 25 }, total: 1 }}
/>
