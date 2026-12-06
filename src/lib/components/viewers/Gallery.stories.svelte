<script module lang="ts">
	import { expect } from 'storybook/test';
	import preview from '../../../../.storybook/preview';
	import Gallery from './Gallery.svelte';
	import { getDetail } from '#lib/indexer/mock.ts';

	const { Story } = preview.meta({ component: Gallery });
	const posters = getDetail('wpa_posters_collection')!;
	const images = posters.files.filter((f) => f.format === 'JPEG');
</script>

<!-- A hanging of plates; one opens in the lightbox. -->
<Story
	name="Hanging"
	args={{ title: posters.title, images }}
	play={async ({ canvas, userEvent }) => {
		await userEvent.click(canvas.getByRole('button', { name: 'Open plate 2' }));
		await expect(canvas.getByRole('dialog', { name: 'Plate 2' })).toBeVisible();
		await userEvent.click(canvas.getByRole('button', { name: 'Close' }));
		await expect(canvas.queryByRole('dialog')).toBeNull();
	}}
/>

<!-- One photograph. -->
<Story name="Single image" args={{ title: 'Earthrise', images: images.slice(0, 1) }} />
