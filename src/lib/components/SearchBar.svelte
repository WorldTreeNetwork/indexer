<!--
	The catalogue's search: a title query, or a 40-hex infohash, or an exact
	identifier. A plain GET form to /search, so it works before JavaScript.
-->
<script lang="ts">
	import { resolve } from '$app/paths';
	import { MEDIATYPES } from '#lib/indexer/mediatypes.ts';
	import type { Mediatype } from '#lib/indexer/types.ts';

	interface Props {
		q?: string;
		year?: string;
		language?: string;
		mode?: 'title';
		mediatype?: Mediatype | 'all';
		/** `grand` sits in the facade; `compact` sits in the header and results. */
		size?: 'grand' | 'compact';
		/** Dark nave behind it, or the light stone page. */
		ground?: 'nave' | 'stone';
	}

	let {
		q = '',
		year,
		language,
		mode,
		mediatype = 'all',
		size = 'compact',
		ground = 'stone'
	}: Props = $props();

	const grand = $derived(size === 'grand');
	const onNave = $derived(ground === 'nave');
	const typeValue = (id: Mediatype) => (id === '' ? 'unclassified' : id);
</script>

<form
	action={resolve('/search')}
	method="GET"
	role="search"
	class={[
		'flex w-full items-stretch',
		grand ? 'max-w-3xl flex-wrap gap-y-3 lg:flex-nowrap lg:gap-y-0' : 'max-w-2xl gap-0'
	]}
>
	{#if mode === 'title'}<input type="hidden" name="mode" value="title" />{:else}
		{#if year}<input type="hidden" name="year" value={year} />{/if}
		{#if language}<input type="hidden" name="language" value={language} />{/if}
	{/if}
	<label class="sr-only" for="search-q-{size}">Search the catalogue</label>
	<input
		id="search-q-{size}"
		name="q"
		type="search"
		value={q}
		autocomplete="off"
		spellcheck="false"
		placeholder={grand
			? 'Search titles, or paste an infohash or identifier'
			: 'Search the catalogue'}
		class={[
			'min-w-0 flex-1 border font-serif placeholder:italic focus:ring-0',
			grand ? 'basis-full px-5 py-4 text-xl lg:basis-auto' : 'px-3 py-2 text-base',
			onNave
				? 'border-gilt-600 bg-ink-950/60 text-stone-50 placeholder:text-stone-400 focus:border-gilt-300'
				: 'border-stone-400 bg-stone-50 text-ink-900 placeholder:text-stone-500 focus:border-gilt-600'
		]}
	/>
	<label class="sr-only" for="search-type-{size}">Media type</label>
	<select
		id="search-type-{size}"
		name="type"
		value={mediatype === '' ? 'unclassified' : mediatype}
		class={[
			'border font-display text-xs tracking-[0.15em] uppercase focus:ring-0',
			grand ? 'flex-1 px-4 py-4 lg:flex-none lg:border-l-0' : 'w-28 border-l-0 px-2 py-2 sm:w-auto',
			onNave
				? 'border-gilt-600 bg-ink-950/60 text-gilt-300 focus:border-gilt-300'
				: 'border-stone-400 bg-stone-100 text-ink-700 focus:border-gilt-600'
		]}
	>
		<option value="all">All media</option>
		{#each MEDIATYPES as m (m.slug)}
			<option value={typeValue(m.id)}>{m.label}</option>
		{/each}
	</select>
	<button
		type="submit"
		class={[
			'inscription border font-semibold transition-colors',
			grand ? 'border-l-0 px-8 py-4 text-sm' : 'border-l-0 px-3 py-2 text-xs sm:px-4',
			onNave
				? 'border-gilt-500 bg-gilt-500 text-ink-950 hover:bg-gilt-300'
				: 'border-ink-800 bg-ink-800 text-gilt-300 hover:bg-ink-950'
		]}
	>
		Search
	</button>
</form>
