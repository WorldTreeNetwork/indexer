<script lang="ts">
	import { resolve } from '$app/paths';
	import Facade from '#lib/components/Facade.svelte';
	import LedgerPanel from '#lib/components/LedgerPanel.svelte';
	import MediaPortal from '#lib/components/MediaPortal.svelte';
	import SearchBar from '#lib/components/SearchBar.svelte';
	import { MEDIATYPES } from '#lib/indexer/mediatypes.ts';
	import { onMount } from 'svelte';
	import { loadCatalog, toLedger } from '#lib/indexer/catalog.ts';
	import { ENDPOINTS } from '#lib/indexer/config.ts';
	import type { Ledger } from '#lib/indexer/types.ts';
	import { searchHref } from '#lib/indexer/search-url.ts';

	let ledger = $state<Ledger>();
	onMount(() => {
		loadCatalog()
			.then((c) => (ledger = toLedger(c)))
			.catch(() => {
				// The figures stay as placeholders when the catalog is unreachable.
			});
	});
	const suggestions = ['the shadow', 'apollo 11', 'grateful dead', 'prelinger', 'alice wonderland'];

	const tenets = [
		{
			title: 'Open to all',
			body: 'No account, no fee, no reading list kept. The catalogue answers anyone who asks, and its whole contents can be carried away as one torrent.'
		},
		{
			title: 'Kept by its readers',
			body: 'Every browser that joins the mesh holds pieces of the catalogue and passes them on. The more people read, the less the library has to serve.'
		},
		{
			title: 'Signed and verifiable',
			body: 'Each edition of the catalogue is signed by its publisher. Every piece, from any source, is checked against that signature before it is used.'
		}
	];
</script>

<svelte:head>
	<title>WorldTree · Open Stacks</title>
	<meta name="description" content="A free, open catalogue of the Internet Archive's torrents." />
</svelte:head>

<Facade inscription="Free to all" kicker="The open stacks of the Internet Archive">
	<h1 class="max-w-3xl font-serif text-4xl leading-tight text-stone-50 sm:text-5xl md:text-6xl">
		Every work in the archive, <em class="text-gilt-300">catalogued in the open.</em>
	</h1>
	<SearchBar size="grand" ground="nave" />
	<p class="text-sm text-stone-400">
		Try
		{#each suggestions as s, i (s)}
			<a
				class="text-gilt-300 underline decoration-gilt-700 underline-offset-4 hover:decoration-gilt-300"
				href={searchHref({ q: s })}
			>
				{s}
			</a>{i < suggestions.length - 1 ? ' · ' : ''}
		{/each}
	</p>
</Facade>

<div class="stone">
	<div class="mx-auto max-w-6xl px-4 py-7 sm:px-8">
		{#if ledger}
			<LedgerPanel {ledger} variant="summary" />
		{:else}
			<div class="h-[4.9rem] border-y border-gilt-600/50" aria-hidden="true"></div>
		{/if}
	</div>
</div>

<section class="mx-auto max-w-6xl px-4 pt-8 sm:px-8" aria-labelledby="halls">
	<div class="text-center">
		<p class="deco-rule mx-auto max-w-md text-xs" aria-hidden="true">◆</p>
		<h2 id="halls" class="inscription mt-4 text-2xl text-ink-900 sm:text-3xl">The halls</h2>
		<p class="mx-auto mt-3 max-w-xl text-ink-500">
			Ten kinds of holding, each with its own reading room. Choose one to search within it.
		</p>
	</div>
	<ul class="mt-10 grid grid-cols-2 gap-4 sm:grid-cols-3 lg:grid-cols-5">
		{#each MEDIATYPES as info (info.slug)}
			<li><MediaPortal {info} /></li>
		{/each}
	</ul>
	<p class="mt-6 text-center text-sm">
		<a href={resolve('/media')} class="inscription text-xs text-gilt-700 hover:underline">
			Every format, and how it is shown ›
		</a>
	</p>
</section>

<section class="mx-auto mt-20 max-w-6xl px-4 sm:px-8" aria-labelledby="charter">
	<h2 id="charter" class="sr-only">Charter</h2>
	<ol class="grid gap-px border border-stone-300 bg-stone-300 md:grid-cols-3">
		{#each tenets as t, i (t.title)}
			<li class="stone flex flex-col gap-3 p-8">
				<span class="font-display text-4xl text-gilt-500">{['I', 'II', 'III'][i]}</span>
				<h3 class="inscription text-base text-ink-900">{t.title}</h3>
				<p class="leading-relaxed text-ink-700">{t.body}</p>
			</li>
		{/each}
	</ol>
</section>

<section class="mx-auto mt-20 max-w-6xl px-4 sm:px-8" aria-labelledby="machines">
	<div class="nave keyline grid gap-8 p-8 md:grid-cols-[1fr_1.3fr]">
		<div>
			<h2 id="machines" class="inscription text-xl text-gilt-300">For your own software</h2>
			<p class="mt-3 text-stone-300">
				The same catalogue speaks Torznab to media managers, runs a BitTorrent tracker, and is
				itself a torrent you can seed.
			</p>
			<a
				href={resolve('/ledger')}
				class="inscription mt-5 inline-block border border-gilt-500 px-4 py-2 text-xs text-gilt-300 hover:bg-gilt-500 hover:text-ink-950"
			>
				Open the register
			</a>
		</div>
		<dl class="grid gap-3 font-mono text-xs text-stone-200">
			{#each [['Torznab', ENDPOINTS.torznab], ['Tracker', ENDPOINTS.announceUdp], ['Catalogue torrent', ENDPOINTS.indexTorrent], ['Mesh signalling', ENDPOINTS.mesh]] as [k, v] (k)}
				<div class="border-b border-gilt-700/40 pb-2">
					<dt class="inscription font-display text-[0.6rem] text-gilt-400">{k}</dt>
					<dd class="mt-1 break-all">{v}</dd>
				</div>
			{/each}
		</dl>
	</div>
</section>
