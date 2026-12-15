<script module lang="ts">
	import { expect } from 'storybook/test';
	import preview from '../../../.storybook/preview';
	import ResultRow from './ResultRow.svelte';
	import type { LibraryContext } from '#lib/indexer/catalog.ts';
	import { magnetUri } from '#lib/indexer/format.ts';
	import { getRecord } from '#lib/indexer/mock.ts';

	const { Story } = preview.meta({ component: ResultRow });
	const episode = getRecord('otr_the_shadow_e001')!;
	const unclassified = getRecord('misc_upload_8f2a')!;
	const film = getRecord('nosferatu_1922')!;
	const context: LibraryContext = {
		identifier: film.identifier,
		tier: 'strong',
		metadata: 'bound',
		creators: ['<b>Alice</b>'],
		creators_truncated: true,
		year: 1922,
		languages: ['en'],
		matched: [{ term: 'alice', fields: ['creator'] }]
	};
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

<!-- Unsigned values render literally and do not change signed links. -->
<Story
	name="Library edition"
	args={{ record: film, context }}
	play={async ({ canvas, canvasElement }) => {
		await expect(canvas.getByText('<b>Alice</b>', { exact: false })).toBeVisible();
		await expect(canvasElement.querySelector('b')).toBeNull();
		await expect(canvas.getByRole('link', { name: 'Magnet' })).toHaveAttribute(
			'href',
			magnetUri(film.infohash, film.title, film.identifier)
		);
	}}
/>
<!-- Partial matches stay in the same list and disclose unmatched clues. -->
<Story
	name="Weaker library match"
	args={{
		record: film,
		context: { ...context, tier: 'weak', matched: [{ term: 'dusk', fields: [] }] }
	}}
/>
<!-- Absent or mismatched metadata does not invent edition details. -->
<Story
	name="Missing library metadata"
	args={{
		record: film,
		context: { ...context, metadata: 'absent', creators: [], year: null, languages: [] }
	}}
/>
<Story
	name="Mismatched library metadata"
	args={{
		record: film,
		context: { ...context, metadata: 'mismatch', creators: [], year: null, languages: [] }
	}}
/>
<Story
	name="Bound empty metadata"
	args={{ record: film, context: { ...context, creators: [], year: null, languages: [] } }}
/>
