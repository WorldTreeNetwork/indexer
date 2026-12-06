<script module lang="ts">
	import preview from '../../../.storybook/preview';
	import MediaGlyph from './MediaGlyph.svelte';
	import { MEDIATYPES } from '#lib/indexer/mediatypes.ts';

	const { Story } = preview.meta({ component: MediaGlyph });
</script>

<!-- A book, for texts. -->
<Story name="Texts" args={{ mediatype: 'texts', label: 'Texts', class: 'size-16 text-gilt-600' }} />

<!-- The diamond, for items without a mediatype. -->
<Story
	name="Unclassified"
	args={{ mediatype: '', label: 'Unclassified', class: 'size-16 text-gilt-600' }}
/>

<!-- Every glyph side by side, to check they read as one set. -->
<Story name="All glyphs" args={{ mediatype: 'texts' }}>
	{#snippet template()}
		<ul class="flex flex-wrap gap-6 text-gilt-600">
			{#each MEDIATYPES as m (m.slug)}
				<li class="flex flex-col items-center gap-2 text-xs">
					<MediaGlyph mediatype={m.id} class="size-12" />{m.label}
				</li>
			{/each}
		</ul>
	{/snippet}
</Story>
