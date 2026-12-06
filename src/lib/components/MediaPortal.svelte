<!-- An arched doorway into one kind of media: glyph, name, motto. -->
<script lang="ts">
	import { resolve } from '$app/paths';
	import type { MediatypeInfo } from '#lib/indexer/mediatypes.ts';
	import { searchHref } from '#lib/indexer/search-url.ts';
	import MediaGlyph from './MediaGlyph.svelte';

	interface Props {
		info: MediatypeInfo;
		/** Where the doorway leads: a browse of this type, or its row on the media page. */
		to?: 'browse' | 'coverage';
	}

	let { info, to = 'browse' }: Props = $props();

	const href = $derived(
		to === 'coverage' ? resolve(`/media#${info.slug}`) : searchHref({ q: '', mediatype: info.id })
	);
</script>

<a
	{href}
	class="group stone relative flex h-full flex-col items-center gap-3 rounded-t-full border border-stone-300 px-4 pt-10 pb-6 text-center transition-colors hover:border-gilt-500"
>
	<span
		class="flex size-16 items-center justify-center rounded-full border border-gilt-500/60 text-gilt-600 transition-colors group-hover:bg-ink-900 group-hover:text-gilt-300"
	>
		<MediaGlyph mediatype={info.id} class="size-8" />
	</span>
	<span class="inscription text-sm text-ink-900">{info.label}</span>
	<span class="text-sm leading-snug text-ink-500 italic">{info.motto}</span>
	<span
		class="absolute inset-x-6 bottom-2 h-px bg-gradient-to-r from-transparent via-gilt-500/60 to-transparent"
	></span>
</a>
