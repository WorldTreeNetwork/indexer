<script module lang="ts">
	import { expect } from 'storybook/test';
	import preview from '../../../.storybook/preview';
	import SearchNotice from './SearchNotice.svelte';

	const { Story } = preview.meta({ component: SearchNotice });
</script>

<!-- A ranked answer is complete and ordered: nothing to say. -->
<Story
	name="Ranked"
	args={{ result: { ranked: true, total: 1234, totalIsLowerBound: false } }}
	play={async ({ canvasElement }) => {
		await expect(canvasElement.querySelector('[data-notice]')).toBeNull();
	}}
/>

<!-- The index is still starting, so the scan answered, cut at its window. -->
<Story
	name="Scan, counts partial"
	args={{
		result: { ranked: false, total: 1000, totalIsLowerBound: true, truncated: 'window' }
	}}
	play={async ({ canvas }) => {
		await expect(canvas.getByText(/relevance index is not ready/)).toBeVisible();
		await expect(canvas.getByText(/only the first matches found/)).toBeVisible();
	}}
/>

<!-- The scan found every match; only the order differs. -->
<Story
	name="Scan, complete"
	args={{ result: { ranked: false, total: 12, totalIsLowerBound: false } }}
	play={async ({ canvas }) => {
		await expect(canvas.getByText(/relevance index is not ready/)).toBeVisible();
		await expect(canvas.queryByText(/only the first matches found/)).toBeNull();
	}}
/>

<!-- The page asked for is past the ranked depth: exact totals, no records. -->
<Story
	name="Past the depth"
	args={{ result: { ranked: true, total: 50000, totalIsLowerBound: false, truncated: 'depth' } }}
	play={async ({ canvas }) => {
		await expect(canvas.getByText(/first 10,000 matches/)).toBeVisible();
	}}
/>

<!-- The catalogue refused the search for load. -->
<Story
	name="Busy"
	args={{ result: { ranked: true, total: 0, totalIsLowerBound: false, truncated: 'busy' } }}
/>

<!-- The search would read too much of the catalogue. -->
<Story
	name="Over budget"
	args={{ result: { ranked: false, total: 0, totalIsLowerBound: false, truncated: 'budget' } }}
/>

<!-- An infohash resolves to one record; it is never ranked. -->
<Story
	name="Exact infohash"
	args={{ result: { ranked: false, exact: 'infohash', total: 1, totalIsLowerBound: false } }}
	play={async ({ canvas }) => {
		await expect(canvas.getByText('Looked up by infohash.')).toBeVisible();
		await expect(canvas.queryByText(/relevance index/)).toBeNull();
	}}
/>

<!-- An identifier nobody has. -->
<Story
	name="Exact identifier, not found"
	args={{ result: { ranked: false, exact: 'identifier', total: 0, totalIsLowerBound: false } }}
/>
