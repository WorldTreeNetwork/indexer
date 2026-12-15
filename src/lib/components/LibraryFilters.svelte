<script lang="ts">
	import type { SearchQuery } from '#lib/indexer/types.ts';
	import type { LibraryFacets } from '#lib/indexer/catalog.ts';
	import { filterError, searchHref, withFilters } from '#lib/indexer/search-url.ts';
	let {
		query,
		facets,
		loading = false,
		unavailable = false,
		onapply
	}: {
		query: SearchQuery;
		facets?: LibraryFacets | null;
		loading?: boolean;
		unavailable?: boolean;
		onapply: (query: SearchQuery) => void;
	} = $props();
	let year = $state('');
	let language = $state('');
	let error = $state<string>();
	$effect(() => {
		year = query.year ?? '';
		language = query.language ?? '';
		error = undefined;
	});
	const enabled = $derived(query.mode !== 'title' && /[\p{L}\p{N}]/u.test(query.q));
	const languageFacet = $derived(!loading && !unavailable ? facets?.language : undefined);
	const yearFacet = $derived(!loading && !unavailable ? facets?.year : undefined);
</script>

<div class="mb-5 border-y border-stone-300 py-4">
	<form
		onsubmit={(event) => {
			event.preventDefault();
			error = filterError(year, language);
			if (!error && enabled) onapply(withFilters(query, year, language));
		}}
	>
		<fieldset>
			<legend class="inscription mb-3 text-xs text-gilt-700">Narrow library results</legend>
			<p id="filter-help" class="mb-3 text-sm text-ink-500">
				Language and year combine. Multiple languages match any selected code. Years include both
				endpoints.
			</p>
			<div class="flex flex-col gap-3 sm:flex-row sm:items-end">
				<div class="min-w-0 flex-1">
					<label class="block text-sm text-ink-700" for="library-language">Language codes</label>
					<input
						id="library-language"
						bind:value={language}
						disabled={!enabled}
						aria-describedby="filter-help language-help"
						aria-invalid={error ? 'true' : undefined}
						class="mt-1 w-full border border-stone-400 bg-stone-50 px-3 py-2 text-ink-900 disabled:opacity-50"
						placeholder="en or en,ar"
					/>
					<p id="language-help" class="mt-1 text-xs text-ink-500">
						Two-letter codes, such as en (English), ar (Arabic), fr (French).
					</p>
				</div>
				<div class="min-w-0 flex-1">
					<label class="block text-sm text-ink-700" for="library-year">Year or range</label>
					<input
						id="library-year"
						bind:value={year}
						disabled={!enabled}
						aria-describedby="filter-help year-help"
						aria-invalid={error ? 'true' : undefined}
						class="mt-1 w-full border border-stone-400 bg-stone-50 px-3 py-2 text-ink-900 disabled:opacity-50"
						placeholder="1900-1999"
					/>
					<p id="year-help" class="mt-1 text-xs text-ink-500">
						1979, 1900-1999, 1900- or -1999; years 1–9999.
					</p>
				</div>
				<button
					disabled={!enabled}
					class="inscription shrink-0 border border-ink-800 bg-ink-800 px-4 py-2 text-xs text-gilt-300 disabled:opacity-50"
					type="submit"
				>
					Apply filters
				</button>
			</div>
		</fieldset>
		{#if error}<p role="alert" class="mt-2 text-sm text-oxblood-600">{error}</p>{/if}
	</form>
	{#if !enabled}<p class="mt-2 text-sm text-ink-500">
			{query.mode === 'title'
				? 'Language and year filters are unavailable in title search.'
				: 'Enter search words to apply language and year filters. Hall browsing is unfiltered.'}
		</p>{/if}
	{#if query.year || query.language}<p class="mt-3 text-sm text-ink-700">
			Selected: {query.language ? `language ${query.language}` : ''}{query.language && query.year
				? ' · '
				: ''}{query.year ? `year ${query.year}` : ''}.
			<a class="text-gilt-700 underline" href={searchHref(withFilters(query, '', ''))}>
				Clear filters
			</a>
		</p>{/if}
	{#if enabled}
		<details class="mt-3 text-sm text-ink-500">
			<summary class="cursor-pointer text-gilt-700">Filter distributions</summary>
			<p class="mt-2">
				Each distribution removes only its own filter and keeps the other filters. Counts are not
				totals after applying a filter: weaker matches can change, and multilingual items overlap.
			</p>
			<div class="mt-2 grid gap-3 sm:grid-cols-2">
				<div>
					<p class="font-semibold">Language · language filter removed</p>
					{#if loading}<p>Loading counts…</p>{:else if !languageFacet}<p>
							Language counts unavailable. You can still enter codes.
						</p>{:else}
						<p>
							{languageFacet.strong_total + languageFacet.weak_total} matches in this scope · {languageFacet.unknown}
							with unknown language
						</p>
						<ul class="mt-1 max-h-40 overflow-y-auto">
							{#each languageFacet.values as value (value.code)}<li>
									{value.code}: {value.count}
								</li>{/each}
						</ul>
					{/if}
				</div>
				<div>
					<p class="font-semibold">Year · year filter removed</p>
					{#if loading}<p>Loading counts…</p>{:else if !yearFacet}<p>
							Year counts unavailable. You can still enter a range.
						</p>{:else}
						<p>
							{yearFacet.strong_total + yearFacet.weak_total} matches in this scope · {yearFacet.unknown}
							with unknown year
						</p>
						<ul class="mt-1 max-h-40 overflow-y-auto">
							{#each yearFacet.buckets as bucket (bucket.min)}<li>
									{bucket.min}–{bucket.max}: {bucket.count}
								</li>{/each}
						</ul>
					{/if}
				</div>
			</div>
		</details>
	{/if}
</div>
