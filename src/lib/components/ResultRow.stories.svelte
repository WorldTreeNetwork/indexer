<script module lang="ts">
	import { expect } from 'storybook/test';
	import preview from '../../../.storybook/preview';
	import ResultRow from './ResultRow.svelte';
	import { magnetUri } from '#lib/indexer/format.ts';
	import { getRecord } from '#lib/indexer/mock.ts';

	const { Story } = preview.meta({ component: ResultRow });
	const episode = getRecord('otr_the_shadow_e001')!;
	const unclassified = getRecord('misc_upload_8f2a')!;
	const film = getRecord('nosferatu_1922')!;
</script>

<!-- A result in a list, with its ordinal. The magnet uses the Archive. -->
<Story
	name="Audio episode"
	args={{ record: episode, ordinal: 2 }}
	play={async ({ canvas }) => {
		await expect(canvas.getByRole('link', { name: 'Magnet' })).toHaveAttribute(
			'href',
			magnetUri(episode.infohash, episode.title, episode.identifier)
		);
	}}
/>

<!-- A film. -->
<Story name="Film" args={{ record: film, ordinal: 1 }} />

<!-- An item with no mediatype and no collections. -->
<Story name="Unclassified" args={{ record: { ...unclassified, collections: [] } }} />

<!-- A failed thumbnail leaves the useful catalogue row and magnet visible. -->
<Story
	name="Broken thumbnail"
	args={{ record: film, ordinal: 1 }}
	play={async ({ canvas, canvasElement }) => {
		canvasElement.querySelector('img')!.dispatchEvent(new Event('error'));
		await expect(canvas.getByRole('link', { name: film.title })).toBeVisible();
		await expect(canvas.getByRole('link', { name: 'Magnet' })).toHaveAttribute(
			'href',
			magnetUri(film.infohash, film.title, film.identifier)
		);
		await expect(canvasElement.querySelector('img')).not.toBeVisible();
	}}
/>

<!-- Each collection opens its own item record, including names needing URL encoding. -->
<Story
	name="Collection links"
	args={{ record: { ...film, collections: ['prelinger', 'a collection & more/#?'] } }}
	play={async ({ canvas }) => {
		await expect(canvas.getByRole('link', { name: 'prelinger' })).toHaveAttribute(
			'href',
			'/item/?id=prelinger'
		);
		await expect(canvas.getByRole('link', { name: 'a collection & more/#?' })).toHaveAttribute(
			'href',
			'/item/?id=a%20collection%20%26%20more%2F%23%3F'
		);
	}}
/>
