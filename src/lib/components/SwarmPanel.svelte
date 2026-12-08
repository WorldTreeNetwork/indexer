<!--
	How to get an item over BitTorrent: the swarm as this server's tracker
	sees it, the magnet, the .torrent at archive.org, and the trackers.
-->
<script lang="ts">
	import { formatCount, magnetUri } from '#lib/indexer/format.ts';
	import type { IndexRecord, Swarm } from '#lib/indexer/types.ts';
	import Hash from './Hash.svelte';

	interface Props {
		record: IndexRecord;
		/** Tracker counts, when known. */
		swarm?: Swarm;
		trackers: string[];
	}

	let { record, swarm, trackers }: Props = $props();

	const torrentUrl = $derived(
		`https://archive.org/download/${encodeURIComponent(record.identifier)}/${encodeURIComponent(record.identifier)}_archive.torrent`
	);
</script>

<section class="stone keyline p-5" aria-labelledby="swarm-{record.identifier}">
	<h2 id="swarm-{record.identifier}" class="inscription text-sm text-ink-800">The swarm</h2>

	{#if swarm}
		<dl class="mt-4 grid grid-cols-3 gap-2 text-center">
			{#each [['Seeding', swarm.seeders], ['Fetching', swarm.leechers], ['Completed', swarm.completed]] as [label, n] (label)}
				<div class="flex flex-col-reverse border border-stone-300 bg-stone-50 py-3">
					<dt class="inscription mt-1 text-[0.6rem] text-stone-500">{label}</dt>
					<dd class="font-display text-2xl text-ink-900">{formatCount(n as number)}</dd>
				</div>
			{/each}
		</dl>
	{/if}

	<div class="mt-4 flex flex-col gap-2">
		<!-- eslint-disable svelte/no-navigation-without-resolve -- external magnet and archive.org URLs -->
		<a
			href={magnetUri(record.infohash, record.title, trackers)}
			class="inscription block border border-gilt-600 bg-gilt-500 px-4 py-2.5 text-center text-xs text-ink-950 hover:bg-gilt-300"
		>
			Open magnet link
		</a>
		<a
			href={torrentUrl}
			rel="external"
			class="inscription block border border-ink-800 px-4 py-2.5 text-center text-xs text-ink-800 hover:bg-ink-800 hover:text-gilt-300"
		>
			Download .torrent
		</a>
		<!-- eslint-enable svelte/no-navigation-without-resolve -->
	</div>

	<p class="mt-4 text-sm">
		<span class="text-stone-500">Infohash</span><br /><Hash
			value={record.infohash}
			label="infohash"
			keep={0}
		/>
	</p>

	{#if trackers.length}
		<details class="mt-3 text-sm">
			<summary class="cursor-pointer text-ink-500">Trackers ({trackers.length})</summary>
			<ul class="mt-2 space-y-1">
				{#each trackers as t (t)}
					<li><code class="font-mono text-xs break-all text-ink-700">{t}</code></li>
				{/each}
			</ul>
		</details>
	{/if}
	<p class="mt-3 text-xs text-stone-500 italic">
		archive.org is a webseed for every item, so a download completes even with no other peers.
	</p>
</section>
