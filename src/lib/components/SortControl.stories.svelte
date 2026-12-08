<script module lang="ts">
	import { expect } from 'storybook/test';
	import preview from '../../../.storybook/preview';
	import SortControl from './SortControl.svelte';

	const { Story } = preview.meta({ component: SortControl });
</script>

<!-- The default: the catalogue's relevance order. -->
<Story
	name="Relevance"
	args={{ query: { q: 'the shadow', mediatype: 'all', page: 2, perPage: 25 } }}
	play={async ({ canvas }) => {
		await expect(canvas.getByRole('link', { name: 'Relevance' })).toHaveAttribute(
			'aria-current',
			'true'
		);
		// Identifier is a link to the same page, sorted.
		await expect(canvas.getByRole('link', { name: /Identifier/ })).toHaveAttribute(
			'href',
			expect.stringContaining('sort=identifier')
		);
	}}
/>

<!-- Identifier reorders the page in hand; the label says so. -->
<Story
	name="Identifier"
	args={{
		query: { q: 'the shadow', mediatype: 'audio', page: 1, perPage: 25, sort: 'identifier' }
	}}
	play={async ({ canvas }) => {
		await expect(canvas.getByRole('link', { name: /Identifier/ })).toHaveAttribute(
			'aria-current',
			'true'
		);
		await expect(canvas.getByText('(this page)')).toBeVisible();
		// Relevance is the default, so its link carries no sort parameter.
		await expect(canvas.getByRole('link', { name: 'Relevance' })).not.toHaveAttribute(
			'href',
			expect.stringContaining('sort=')
		);
	}}
/>
