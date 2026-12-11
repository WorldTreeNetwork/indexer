<script lang="ts">
	import { page } from '$app/state';
	import MediaGlyph from '#lib/components/MediaGlyph.svelte';
	import Pagination from '#lib/components/Pagination.svelte';
	import ResultRow from '#lib/components/ResultRow.svelte';
	import SearchBar from '#lib/components/SearchBar.svelte';
	import SearchNotice from '#lib/components/SearchNotice.svelte';
	import SortControl from '#lib/components/SortControl.svelte';
	import { formatCount } from '#lib/indexer/format.ts';
	import { MEDIATYPES, mediatypeInfo } from '#lib/indexer/mediatypes.ts';
	import { search, type CatalogSearch } from '#lib/indexer/catalog.ts';
	import { RANKED_DEPTH } from '#lib/indexer/config.ts';
	import { parseSearch, searchHref } from '#lib/indexer/search-url.ts';
	import type { Mediatype } from '#lib/indexer/types.ts';

	const query = $derived(parseSearch(page.url.searchParams));
	const empty = (q: typeof query): CatalogSearch => ({
		records: [],
		total: 0,
		totalIsLowerBound: false,
		page: q.page,
		perPage: q.perPage,
		counts: {},
		ranked: false
	});

	let result = $state<CatalogSearch>(empty(parseSearch(new URLSearchParams())));
	let loading = $state(false);
	let failure = $state<string | null>(null);
	const counts = $derived(result.counts);
	const words = $derived(
		query.q
			.trim()
			.split(/\s+/)
			.filter((word) => /[\p{L}\p{N}]/u.test(word))
	);
	const fewerWords = $derived(
		!loading &&
			!failure &&
			result.total === 0 &&
			result.records.length === 0 &&
			!result.truncated &&
			!result.totalIsLowerBound &&
			!result.exact &&
			words.length > 1
			? words.map((_, removed) => words.filter((_, i) => i !== removed).join(' '))
			: []
	);
	// Relevance is the catalogue's order. Identifier reorders the page in hand
	// (the catalogue has no sort); a scan answer is already in identifier order.
	const records = $derived(
		query.sort === 'identifier' && result.ranked
			? result.records.toSorted((a, b) => (a.identifier < b.identifier ? -1 : 1))
			: result.records
	);

	// Ask the catalog whenever the URL's search changes; a newer search wins.
	$effect(() => {
		const q = query;
		if (!q.q.trim() && (q.mediatype === 'all' || q.mediatype === undefined)) {
			result = empty(q);
			failure = null;
			loading = false;
			return;
		}
		let stale = false;
		loading = true;
		search(q)
			.then((r) => {
				if (stale) return;
				result = r;
				failure = null;
			})
			.catch((e: unknown) => {
				if (!stale) failure = e instanceof Error ? e.message : String(e);
			})
			.finally(() => {
				if (!stale) loading = false;
			});
		return () => {
			stale = true;
		};
	});
	const typeInfo = $derived(
		query.mediatype && query.mediatype !== 'all' ? mediatypeInfo(query.mediatype) : undefined
	);

	const suggestions: Record<string, string[]> = {
		texts: ['apollo flight journal', 'alice', 'popular mechanics'],
		movies: ['prelinger', 'night living dead', 'nosferatu'],
		audio: ['the shadow', 'apollo mission audio', 'moby dick'],
		etree: ['grateful dead', 'phish', 'live'],
		software: ['oregon trail', 'prince persia', 'simcity'],
		image: ['earthrise', 'sanborn', 'posters'],
		data: ['census', 'climate', 'wikidata'],
		web: ['geocities', 'yahoo answers'],
		collection: ['prelinger', 'nasa', 'grateful dead'],
		unclassified: ['untitled'],
		all: ['the shadow', 'apollo 11', 'grateful dead', 'prelinger']
	};
	const TYPES: { slug: string; id: Mediatype | 'all'; label: string }[] = [
		{ slug: 'all', id: 'all', label: 'All media' },
		...MEDIATYPES
	];

	const tries = $derived(suggestions[typeInfo?.slug ?? 'all'] ?? suggestions.all);
</script>

<svelte:head>
	<title>{query.q ? `“${query.q}” · ` : ''}Catalogue · WorldTree</title>
</svelte:head>

<!-- Search band: just the box, so results start near the top of the screen. -->
<div class="nave border-b border-gilt-600/40">
	<div class="mx-auto max-w-6xl px-4 py-3 sm:px-8">
		{#key page.url.search}
			<SearchBar q={query.q} mediatype={query.mediatype} size="compact" ground="nave" />
		{/key}
	</div>
</div>

{#snippet typeLink(
	m: { slug: string; id: Mediatype | 'all'; label: string },
	layout: 'rail' | 'chip'
)}
	{@const active = query.mediatype === m.id}
	{@const n = counts[m.id] ?? 0}
	<a
		href={searchHref({ q: query.q, mediatype: m.id, perPage: query.perPage, sort: query.sort })}
		aria-current={active ? 'true' : undefined}
		class={[
			'flex items-center gap-2',
			layout === 'rail'
				? [
						'border-l-2 px-3 py-1.5',
						active
							? 'border-gilt-500 bg-ink-900 text-gilt-300'
							: 'border-transparent text-ink-700 hover:border-stone-400 hover:bg-stone-200/60'
					]
				: [
						'shrink-0 border px-3 py-1 whitespace-nowrap',
						active
							? 'border-ink-900 bg-ink-900 text-gilt-300'
							: 'border-stone-300 bg-stone-50 text-ink-700 hover:border-gilt-500'
					],
			query.q && n === 0 && !active && 'opacity-45'
		]}
	>
		{#if m.id !== 'all'}<MediaGlyph mediatype={m.id} class="size-4 shrink-0" />{/if}
		<span class={layout === 'rail' ? 'flex-1' : ''}>{m.label}</span>
		{#if query.q}<span class="font-mono text-xs opacity-70">{formatCount(n)}</span>{/if}
	</a>
{/snippet}

<div class="mx-auto grid max-w-6xl gap-x-10 px-4 pt-5 pb-10 sm:px-8 lg:grid-cols-[13rem_1fr]">
	<!-- Filter rail, wide screens only; narrow screens get the chip row instead -->
	<aside aria-label="Media type" class="hidden pt-13 lg:block">
		<ul class="space-y-0.5 text-sm">
			{#each TYPES as m (m.slug)}
				<li>{@render typeLink(m, 'rail')}</li>
			{/each}
		</ul>
	</aside>

	<section aria-label="Results" class="min-w-0">
		<!-- One line that says what you are looking at -->
		<div class="flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1">
			<h1 class="font-serif text-2xl text-ink-900">
				{#if query.q}
					{#if result.total > 0}{formatCount(result.total)}{result.totalIsLowerBound ? '+' : ''}
						{result.total === 1 ? 'result' : 'results'}{:else}No results{/if}
					for <em class="text-gilt-700">“{query.q}”</em>
					{#if typeInfo}<span class="text-ink-500">in {typeInfo.label}</span>{/if}
				{:else if typeInfo}{typeInfo.label}{:else}Search the catalogue{/if}
			</h1>
			{#if (query.q || typeInfo) && result.total > query.perPage}
				<p class="font-mono text-xs text-stone-500">
					{formatCount((query.page - 1) * query.perPage + 1)}–{formatCount(
						Math.min(query.page * query.perPage, result.total)
					)}
				</p>
			{/if}
		</div>

		<!-- Media type as a chip row on narrow screens -->
		<nav aria-label="Media type" class="-mx-4 mt-3 overflow-x-auto px-4 lg:hidden">
			<ul class="flex gap-2 pb-1 text-sm">
				{#each TYPES.filter((m) => !query.q || m.id === 'all' || query.mediatype === m.id || (counts[m.id] ?? 0) > 0) as m (m.slug)}
					<li>{@render typeLink(m, 'chip')}</li>
				{/each}
			</ul>
		</nav>

		{#if query.q && result.ranked && result.records.length > 0}
			<div class="mt-3">
				<SortControl {query} />
			</div>
		{/if}

		<div class="mt-4">
			{#if !query.q.trim() && !typeInfo}
				<div class="stone keyline flex flex-col items-center gap-4 px-6 py-14 text-center">
					<p class="max-w-md font-serif text-xl text-ink-800">
						Search by words in the title, or paste an infohash or an exact identifier.
					</p>
					<p class="text-sm text-ink-500">
						Try
						{#each tries as s, i (s)}
							<a
								class="text-gilt-700 underline underline-offset-4"
								href={searchHref({ q: s, mediatype: query.mediatype })}
							>
								{s}
							</a>{i < tries.length - 1 ? ' · ' : ''}
						{/each}
					</p>
				</div>
			{:else if failure}
				<div class="border-l-2 border-oxblood-600 bg-stone-50 px-4 py-6">
					<p class="font-serif text-xl text-ink-800">The catalogue did not answer.</p>
					<p class="mt-1 text-sm text-ink-500">{failure}</p>
				</div>
			{:else if loading && result.records.length === 0}
				<p class="py-14 text-center font-serif text-xl text-stone-500 italic" aria-live="polite">
					Searching the catalogue…
				</p>
			{:else}
				{#if query.q.trim() || result.truncated}
					<SearchNotice result={query.q.trim() ? result : { ...result, ranked: true }} />
				{:else if typeInfo}
					<p class="mb-4 text-sm text-ink-500">Newest catalogue edition first.</p>
				{/if}

				{#if result.records.length === 0 && result.truncated === 'depth'}
					<!-- Past the ranked depth: the notice above says so. -->
				{:else if result.records.length === 0}
					<div class="border-y border-stone-300 py-14 text-center">
						<p class="font-serif text-xl text-ink-800">Nothing in the catalogue matches.</p>
						<p class="mt-2 text-sm text-ink-500">
							{#if typeInfo && counts.all > 0}
								There are {formatCount(counts.all)} matches in other halls.
								<a
									class="text-gilt-700 underline"
									href={searchHref({ q: query.q, perPage: query.perPage })}
								>
									Search all media
								</a>.
							{:else}
								Every word has to appear in the title or identifier. Try fewer words.
							{/if}
						</p>
						{#if fewerWords.length > 0}
							<nav
								aria-label="Try fewer words"
								class="mt-4 flex flex-wrap justify-center gap-x-4 gap-y-2 text-sm"
							>
								{#each fewerWords as q, i (i)}
									<a
										class="text-gilt-700 underline underline-offset-4"
										href={searchHref({ ...query, q, page: 1 })}
									>
										{q}
									</a>
								{/each}
							</nav>
						{/if}
					</div>
				{:else}
					<ol
						start={(query.page - 1) * query.perPage + 1}
						class={['transition-opacity', loading && 'opacity-50']}
						aria-busy={loading}
					>
						{#each records as record, i (record.identifier)}
							<li>
								<ResultRow {record} ordinal={(query.page - 1) * query.perPage + i + 1} />
							</li>
						{/each}
					</ol>
				{/if}
				<div class="mt-8">
					<Pagination
						{query}
						total={result.total}
						totalIsLowerBound={result.totalIsLowerBound}
						depth={result.ranked || (!query.q.trim() && typeInfo) ? RANKED_DEPTH : undefined}
					/>
				</div>
			{/if}
		</div>

		<details class="mt-10 border-t border-stone-300 pt-4 text-sm text-ink-500">
			<summary class="inscription cursor-pointer text-[0.65rem] text-stone-500 hover:text-gilt-700">
				How search works
			</summary>
			<ul class="mt-3 max-w-prose list-disc space-y-1 pl-5 leading-relaxed">
				<li>
					Every word you type must appear in the title or the identifier. Fewer words find more.
				</li>
				<li>
					Results are ranked by relevance, best first, and the counts are exact. While the
					catalogue's relevance index is starting they come in identifier order instead.
				</li>
				<li>
					Sorting by identifier reorders the page you are on; the catalogue ranks only by relevance.
				</li>
				<li>Paste a 40-character infohash or an exact identifier to go straight to one item.</li>
				<li>Choose a hall without search words to browse in newest catalogue edition order.</li>
			</ul>
		</details>
	</section>
</div>
