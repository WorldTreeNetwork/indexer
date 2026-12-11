<script module lang="ts">
	import { expect } from 'storybook/test';
	import preview from '../../../.storybook/preview';
	import ItemRecordPage from './ItemRecordPage.svelte';
	const { Story } = preview.meta({ component: ItemRecordPage });
	const record = {
		identifier: 'catalogue-example',
		title: 'A signed catalogue record',
		mediatype: 'data' as const,
		size: 1024,
		collections: ['public-data'],
		infohash: 'a'.repeat(40)
	};
	const loaded = {
		detail: { ...record, description: 'Description from the Archive.', files: [] },
		extras: { missing: false, restricted: false },
		members: [],
		membersTotal: 0
	};
</script>

<!-- The signed record remains visible while Archive requests are delayed indefinitely. -->
<Story
	name="Delayed metadata"
	args={{ record, enrichment: new Promise(() => {}) }}
	play={async ({ canvas }) => {
		await expect(canvas.getByRole('heading', { level: 1 })).toHaveTextContent(record.title);
		await expect(canvas.getByText('public-data', { exact: true })).toBeVisible();
		await expect(canvas.getByRole('status')).toHaveTextContent('Loading Archive details');
	}}
/>
<!-- A successful response fills the about section and viewer. -->
<Story
	name="Loaded metadata"
	args={{ record, enrichment: Promise.resolve(loaded) }}
	play={async ({ canvas }) => {
		await expect(canvas.getByText(loaded.detail.description)).toBeVisible();
	}}
/>
<!-- Unavailable Archive metadata uses the existing record-only fallback. -->
<Story
	name="Unavailable metadata"
	args={{
		record,
		enrichment: Promise.resolve({
			...loaded,
			detail: { ...loaded.detail, description: '' },
			extras: { missing: true, restricted: false }
		})
	}}
/>
