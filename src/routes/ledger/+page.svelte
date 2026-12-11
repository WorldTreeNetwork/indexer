<script lang="ts">
	import { resolve } from '$app/paths';
	import Hash from '#lib/components/Hash.svelte';
	import LedgerPanel from '#lib/components/LedgerPanel.svelte';
	import MeshPanel from '#lib/components/MeshPanel.svelte';
	import TorznabGuide from '#lib/components/TorznabGuide.svelte';
	import { useMesh } from '#lib/indexer/context.ts';
	import { formatCount } from '#lib/indexer/format.ts';
	import { onMount } from 'svelte';
	import { loadCatalog, toLedger, type CatalogSummary } from '#lib/indexer/catalog.ts';
	import { ENDPOINTS } from '#lib/indexer/config.ts';

	let summary = $state<CatalogSummary>();
	let failure = $state<string>();
	const ledger = $derived(summary && toLedger(summary));
	onMount(() => {
		loadCatalog()
			.then((c) => (summary = c))
			.catch((e: unknown) => (failure = e instanceof Error ? e.message : String(e)));
	});
	const mesh = useMesh();

	const services = [
		{
			title: 'Take the whole catalogue',
			body: 'The catalogue is itself a torrent. Seed it, mirror it, read it offline. This server is its webseed, so it always completes.',
			rows: [
				['Torrent', ENDPOINTS.indexTorrent],
				['Magnet', ENDPOINTS.indexMagnet]
			]
		},
		{
			title: 'Torznab, for media managers',
			body: 'Search the catalogue from Prowlarr. No API key is needed. How to add it, and its limits, are set out below.',
			rows: [
				['Endpoint', ENDPOINTS.torznab],
				['Capabilities', `${ENDPOINTS.torznab}?t=caps`]
			]
		}
	];
</script>

<svelte:head>
	<title>The register · WorldTree</title>
</svelte:head>

<div class="nave border-b border-gilt-600/40">
	<div class="mx-auto max-w-6xl px-4 py-12 sm:px-8">
		<p class="inscription text-xs text-gilt-400">The register</p>
		<h1 class="mt-2 font-serif text-4xl text-stone-50 sm:text-5xl">
			{ledger ? `Edition No. ${formatCount(ledger.sequence)} of the catalogue` : 'The catalogue'}
		</h1>
		<p class="mt-4 max-w-2xl text-lg text-stone-300">
			What is being served, who signed it, and every way to reach it.
		</p>
	</div>
</div>

<div class="mx-auto max-w-6xl space-y-16 px-4 py-12 sm:px-8">
	{#if ledger}
		<LedgerPanel {ledger} />
	{:else if failure}
		<div class="border-l-2 border-oxblood-600 bg-stone-50 px-4 py-6">
			<p class="font-serif text-xl text-ink-800">The catalogue did not answer.</p>
			<p class="mt-1 text-sm text-ink-500">{failure}</p>
		</div>
	{:else}
		<p class="font-serif text-xl text-stone-500 italic">Reading the register…</p>
	{/if}

	<section id="mesh" class="scroll-mt-6" aria-labelledby="mesh-h">
		<h2 id="mesh-h" class="inscription text-lg text-ink-900">The mesh</h2>
		<p class="mt-2 max-w-2xl text-ink-500">
			Not connected. What follows is a preview of a mesh that is still to come.
		</p>
		<div class="mt-6">
			<MeshPanel status={mesh.status} onpreview={() => mesh.preview()} onstop={() => mesh.stop()} />
		</div>
	</section>

	<section aria-labelledby="services-h">
		<h2 id="services-h" class="inscription text-lg text-ink-900">Ways in</h2>
		<ul class="mt-6 grid gap-6 lg:grid-cols-2">
			{#each services as s (s.title)}
				<li class="stone keyline flex flex-col p-6">
					<h3 class="inscription text-sm text-ink-900">{s.title}</h3>
					<p class="mt-3 flex-1 text-ink-700">{s.body}</p>
					<dl class="mt-5 space-y-3 text-sm">
						{#each s.rows as [k, v] (k)}
							<div>
								<dt class="text-xs text-stone-500">{k}</dt>
								<dd><Hash value={v} label="{s.title} {k}" keep={0} /></dd>
							</div>
						{/each}
					</dl>
				</li>
			{/each}
		</ul>
	</section>

	<TorznabGuide />

	<section aria-labelledby="lookup-h">
		<h2 id="lookup-h" class="inscription text-lg text-ink-900">Look up directly</h2>
		<p class="mt-2 text-ink-500">
			The catalogue answers an exact identifier or an infohash with the item’s record.
		</p>
		<div class="mt-5 grid gap-6 md:grid-cols-2">
			{#each [['Identifier', 'night_of_the_living_dead'], ['Infohash', '40 hex characters']] as [label, placeholder] (label)}
				<form action={resolve('/search')} method="GET" class="flex">
					<label class="sr-only" for="lookup-{label}">{label}</label>
					<input
						id="lookup-{label}"
						name="q"
						required
						{placeholder}
						pattern={label === 'Infohash' ? '[0-9a-fA-F]{40}' : undefined}
						class="min-w-0 flex-1 border-stone-400 bg-stone-50 px-3 py-2 font-mono text-sm focus:border-gilt-600 focus:ring-0"
					/>
					<button
						type="submit"
						class="inscription border border-l-0 border-ink-800 bg-ink-800 px-4 text-xs text-gilt-300"
					>
						Find by {label.toLowerCase()}
					</button>
				</form>
			{/each}
		</div>
	</section>

	<section aria-labelledby="segments-h">
		<h2 id="segments-h" class="inscription text-lg text-ink-900">Segments of this edition</h2>
		<p class="mt-2 max-w-3xl text-ink-500">
			The catalogue is cut into sorted segments. Base segments split the identifiers between them;
			delta segments carry what changed since. A new edition reuses every segment it did not change.
		</p>
		<div class="mt-5 max-h-[28rem] overflow-auto border-y border-stone-300">
			<table class="w-full text-left text-sm">
				<thead class="sticky top-0 bg-stone-100">
					<tr class="inscription text-[0.6rem] text-stone-500">
						<th class="py-2 pr-4 font-normal">Seq</th>
						<th class="py-2 pr-4 font-normal">Identifiers</th>
						<th class="py-2 pr-4 text-right font-normal">Entries</th>
						<th class="py-2 text-right font-normal">Pieces</th>
					</tr>
				</thead>
				<tbody>
					{#each summary?.segments ?? [] as s (s.seq)}
						<tr class="border-t border-stone-200">
							<td class="py-1.5 pr-4 font-mono text-xs">{s.seq}</td>
							<td class="py-1.5 pr-4 font-mono text-xs text-ink-500">
								{s.first} → {s.last}
							</td>
							<td class="py-1.5 pr-4 text-right font-mono text-xs">{formatCount(s.entries)}</td>
							<td class="py-1.5 text-right font-mono text-xs">{formatCount(s.chunks)}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	</section>
</div>
