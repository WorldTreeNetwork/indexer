<!--
	How to add the catalogue's Torznab endpoint to a client, and what that
	endpoint will not do. The categories and limits follow
	`openspec/specs/serve-torznab/spec.md`.
-->
<script lang="ts">
	import { ENDPOINTS } from '#lib/indexer/config.ts';
	import Hash from './Hash.svelte';

	const categories = [
		['2000', 'Movies', 'Moving images'],
		['3000', 'Audio', 'Audio and live music'],
		['4000', 'PC', 'Software'],
		['5000', 'TV', 'Moving images in the Archive’s television collections, also under 2000'],
		['7000', 'Books', 'Texts'],
		['8000', 'Other', 'Everything else']
	];
</script>

<section id="torznab" class="scroll-mt-6" aria-labelledby="torznab-h">
	<h2 id="torznab-h" class="inscription text-lg text-ink-900">Adding it to Prowlarr</h2>
	<p class="mt-2 max-w-2xl text-ink-500">
		Prowlarr is the client that fits. Add an indexer of the kind Generic Torznab, with these
		settings.
	</p>
	<dl class="mt-5 grid gap-x-8 gap-y-3 text-sm sm:grid-cols-[auto_1fr]">
		<dt class="text-stone-500">URL</dt>
		<dd><Hash value={ENDPOINTS.origin} label="Prowlarr URL" keep={0} /></dd>
		<dt class="text-stone-500">API Path</dt>
		<dd><code class="font-mono">/api</code>, which Prowlarr fills in by default</dd>
		<dt class="text-stone-500">API Key</dt>
		<dd>None. Leave it empty.</dd>
	</dl>

	<div class="mt-8 grid gap-8 lg:grid-cols-2">
		<table class="w-full self-start text-left text-sm">
			<caption class="inscription mb-3 text-left text-sm text-ink-900">Category numbers</caption>
			<thead>
				<tr class="inscription border-b border-stone-300 text-[0.6rem] text-stone-500">
					<th class="py-2 pr-4 font-normal">Number</th>
					<th class="py-2 pr-4 font-normal">Name</th>
					<th class="py-2 font-normal">What it holds</th>
				</tr>
			</thead>
			<tbody>
				{#each categories as [number, name, holds] (number)}
					<tr class="border-b border-stone-200">
						<td class="py-1.5 pr-4 align-top font-mono text-xs">{number}</td>
						<td class="py-1.5 pr-4 align-top">{name}</td>
						<td class="py-1.5 align-top text-ink-500">{holds}</td>
					</tr>
				{/each}
			</tbody>
		</table>

		<div>
			<h3 class="inscription text-sm text-ink-900">What it will not do</h3>
			<ul class="mt-3 list-disc space-y-2 pl-5 text-sm text-ink-700">
				<li>
					Sonarr and Radarr will mostly fail to parse these names. They are Internet Archive titles,
					not release names.
				</li>
				<li>
					Search takes words only. A record has no year, season, episode or quality to search by.
				</li>
				<li>
					The date on a result is that of the catalogue snapshot, not the day the item was uploaded.
				</li>
				<li>Results carry no seeder or peer counts.</li>
			</ul>
		</div>
	</div>
</section>
