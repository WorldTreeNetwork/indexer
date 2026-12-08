<!--
	Order of the results: relevance (the catalogue's own order for a ranked
	answer) or identifier. The catalogue ranks by relevance only, so
	identifier reorders the page in hand and says so. Both are links; the
	URL is the state.
-->
<script lang="ts">
	import { searchHref } from '#lib/indexer/search-url.ts';
	import type { SearchQuery, SearchSort } from '#lib/indexer/types.ts';

	interface Props {
		query: SearchQuery;
	}

	let { query }: Props = $props();

	const current = $derived<SearchSort>(query.sort ?? 'relevance');
	const choices: { id: SearchSort; label: string; hint?: string }[] = [
		{ id: 'relevance', label: 'Relevance' },
		{ id: 'identifier', label: 'Identifier', hint: 'this page' }
	];
</script>

<nav aria-label="Sort results" class="flex items-center gap-2 text-sm text-ink-500">
	<span>Sort</span>
	<ul class="flex gap-1">
		{#each choices as c (c.id)}
			<li>
				<a
					href={searchHref({ ...query, sort: c.id })}
					aria-current={c.id === current ? 'true' : undefined}
					class={[
						'inline-block border px-2.5 py-0.5',
						c.id === current
							? 'border-ink-900 bg-ink-900 text-gilt-300'
							: 'border-stone-300 bg-stone-50 text-ink-700 hover:border-gilt-500'
					]}
				>
					{c.label}{#if c.hint}<span class="ml-1 text-xs opacity-70">({c.hint})</span>{/if}
				</a>
			</li>
		{/each}
	</ul>
</nav>
