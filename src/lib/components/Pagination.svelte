<!--
	Paging for the results: the range shown, numbered pages with gaps,
	previous/next, and how many results per page. Every control is a link
	(or a GET form), so the URL is the state.
-->
<script lang="ts">
	import { resolve } from '$app/paths';
	import { formatCount } from '#lib/indexer/format.ts';
	import { PER_PAGE_CHOICES, searchHref } from '#lib/indexer/search-url.ts';
	import type { SearchQuery } from '#lib/indexer/types.ts';

	interface Props {
		query: SearchQuery;
		total: number;
		/** The total is a lower bound (the scan was cut at its window). */
		totalIsLowerBound?: boolean;
		/** Only this many matches can be paged through (the ranked depth); the total stays exact. */
		depth?: number;
	}

	let { query, total, totalIsLowerBound = false, depth }: Props = $props();

	const reachable = $derived(depth === undefined ? total : Math.min(total, depth));
	const pages = $derived(Math.max(1, Math.ceil(reachable / query.perPage)));
	const page = $derived(Math.min(query.page, pages));
	const first = $derived(total === 0 ? 0 : (page - 1) * query.perPage + 1);
	const last = $derived(Math.min(page * query.perPage, reachable));

	/** 1 … 4 5 [6] 7 8 … 20 */
	const numbers = $derived.by(() => {
		const out: (number | 'gap')[] = [];
		const wanted = new Set([1, pages, page - 2, page - 1, page, page + 1, page + 2]);
		let prev = 0;
		for (let n = 1; n <= pages; n++) {
			if (!wanted.has(n)) continue;
			if (n - prev > 1) out.push('gap');
			out.push(n);
			prev = n;
		}
		return out;
	});

	const hrefFor = (n: number) => searchHref({ ...query, page: n });
</script>

<nav
	aria-label="Result pages"
	class="flex flex-col gap-4 border-t border-stone-300 pt-5 sm:flex-row sm:items-center sm:justify-between"
>
	<p class="text-sm text-ink-500">
		{#if total === 0}
			No results
		{:else}
			<span class="font-semibold text-ink-800">{formatCount(first)}–{formatCount(last)}</span>
			of {totalIsLowerBound ? 'at least ' : ''}{formatCount(total)}
		{/if}
	</p>

	{#if pages > 1}
		<ul class="flex flex-wrap items-center gap-1">
			<li>
				{#if page > 1}
					<a class="page-link" href={hrefFor(page - 1)} rel="prev">‹ Prev</a>
				{:else}
					<span class="page-link opacity-40" aria-disabled="true">‹ Prev</span>
				{/if}
			</li>
			{#each numbers as n, i (n === 'gap' ? `gap${i}` : n)}
				<li>
					{#if n === 'gap'}
						<span class="px-1 text-stone-500" aria-hidden="true">…</span>
					{:else if n === page}
						<span class="page-link" aria-current="page">{n}</span>
					{:else}
						<a class="page-link" href={hrefFor(n)} aria-label="Page {n}">{n}</a>
					{/if}
				</li>
			{/each}
			<li>
				{#if page < pages}
					<a class="page-link" href={hrefFor(page + 1)} rel="next">Next ›</a>
				{:else}
					<span class="page-link opacity-40" aria-disabled="true">Next ›</span>
				{/if}
			</li>
		</ul>
	{/if}

	<form
		action={resolve('/search')}
		method="GET"
		class="flex items-center gap-2 text-sm text-ink-500"
	>
		{#if query.q}<input type="hidden" name="q" value={query.q} />{/if}
		{#if query.mediatype !== undefined && query.mediatype !== 'all'}
			<input
				type="hidden"
				name="type"
				value={query.mediatype === '' ? 'unclassified' : query.mediatype}
			/>
		{/if}
		{#if query.mode === 'title'}<input type="hidden" name="mode" value="title" />{:else}
			{#if query.year}<input type="hidden" name="year" value={query.year} />{/if}
			{#if query.language}<input type="hidden" name="language" value={query.language} />{/if}
		{/if}
		{#if query.sort === 'identifier'}<input type="hidden" name="sort" value="identifier" />{/if}
		<label for="per-page">Per page</label>
		<select
			id="per-page"
			name="per"
			value={query.perPage}
			onchange={(e) => e.currentTarget.form?.requestSubmit()}
			class="border-stone-400 bg-stone-50 py-1 pr-8 pl-2 font-mono text-sm focus:border-gilt-600 focus:ring-0"
		>
			{#each PER_PAGE_CHOICES as n (n)}
				<option value={n}>{n}</option>
			{/each}
		</select>
		<noscript><button type="submit" class="underline">Apply</button></noscript>
	</form>
</nav>

<style>
	.page-link {
		display: inline-block;
		min-width: 2.25rem;
		border: 1px solid var(--color-stone-400);
		padding: 0.25rem 0.6rem;
		text-align: center;
		font-family: var(--font-mono);
		font-size: 0.8rem;
		color: var(--color-ink-700);
	}
	.page-link[aria-current='page'] {
		border-color: var(--color-ink-800);
		background: var(--color-ink-800);
		color: var(--color-gilt-300);
	}
	a.page-link:hover {
		border-color: var(--color-gilt-600);
		color: var(--color-gilt-700);
	}
</style>
