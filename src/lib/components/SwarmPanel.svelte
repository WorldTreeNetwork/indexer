<!-- Download actions require confirmed public metadata. Restricted items are read at the Archive. -->
<script lang="ts">
	import { itemPageUrl } from '#lib/indexer/archive.ts';
	import { ARCHIVE_TRACKERS } from '#lib/indexer/config.ts';
	import { archiveTorrentUrl, magnetUri } from '#lib/indexer/format.ts';
	import type { ArchiveExtras } from '#lib/indexer/archive.ts';
	import type { IndexRecord } from '#lib/indexer/types.ts';
	import Hash from './Hash.svelte';

	interface Props {
		record: IndexRecord;
		extras?: ArchiveExtras;
	}

	let { record, extras }: Props = $props();

	const torrentUrl = $derived(archiveTorrentUrl(record.identifier));
	const magnet = $derived(magnetUri(record.infohash, record.title, record.identifier));
</script>

<section class="stone keyline p-5" aria-labelledby="download-{record.identifier}">
	<h2 id="download-{record.identifier}" class="inscription text-sm text-ink-800">Download</h2>

	{#if !extras || extras.unavailable}
		<p class="mt-4 text-sm">
			Archive download availability is not confirmed. Check the Archive item page.
		</p>
	{:else if extras.missing}
		<p class="mt-4 text-sm">This item is missing or withdrawn from the Internet Archive.</p>
	{:else if extras.restricted}
		<p class="mt-4 text-sm">
			Read or borrow this item at the Internet Archive with your own Archive login.
		</p>
		{#if extras.availability}
			<dl class="mt-3 text-sm">
				<dt>Available to browse</dt>
				<dd>{extras.availability.available_to_browse ? 'Yes' : 'No'}</dd>
				<dt>Available to borrow</dt>
				<dd>{extras.availability.available_to_borrow ? 'Yes' : 'No'}</dd>
				<dt>Browse copies (available / total)</dt>
				<dd>
					{extras.availability.available_browsable_copies ?? 'Unknown'} / {extras.availability
						.max_browsable_copies ?? 'Unknown'}
				</dd>
				<dt>Borrow copies (available / total)</dt>
				<dd>
					{extras.availability.available_borrowable_copies ?? 'Unknown'} / {extras.availability
						.max_borrowable_copies ?? 'Unknown'}
				</dd>
			</dl>
		{:else}<p class="mt-3 text-sm">
				Public loan availability could not be loaded. Check the Archive item page.
			</p>{/if}
	{:else}
		<div class="mt-4 flex flex-col gap-2">
			<!-- eslint-disable svelte/no-navigation-without-resolve -- archive.org torrent and magnet -->
			<a
				href={torrentUrl}
				rel="external"
				class="inscription block border border-gilt-600 bg-gilt-500 px-4 py-2.5 text-center text-xs text-ink-950 hover:bg-gilt-300"
			>
				Download .torrent
			</a>
			<a
				href={magnet}
				class="inscription block border border-ink-800 px-4 py-2.5 text-center text-xs text-ink-800 hover:bg-ink-800 hover:text-gilt-300"
			>
				Open magnet link
			</a>
			<!-- eslint-enable svelte/no-navigation-without-resolve -->
		</div>
	{/if}
	<p class="mt-4 text-sm">
		<span class="text-stone-500">Infohash</span><br /><Hash
			value={record.infohash}
			label="infohash"
			keep={0}
		/>
	</p>

	{#if extras && !extras.unavailable && !extras.missing && !extras.restricted}
		<details class="mt-3 text-sm">
			<summary class="cursor-pointer text-ink-500">
				Archive trackers ({ARCHIVE_TRACKERS.length})
			</summary>
			<ul class="mt-2 space-y-1">
				{#each ARCHIVE_TRACKERS as t (t)}
					<li><code class="font-mono text-xs break-all text-ink-700">{t}</code></li>
				{/each}
			</ul>
		</details>
		<p class="text-ink-600 mt-3 text-sm">
			This downloads from the Archive’s servers in any client that supports webseeds, and if the
			item changed at the Archive since the last crawl, fetch the current .torrent from the
			<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- archive.org item page -->
			<a class="underline" href={itemPageUrl(record.identifier)} rel="external">
				item’s Archive page
			</a>.
		</p>
	{/if}
	<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- Archive item page -->
	<a class="mt-4 block underline" href={itemPageUrl(record.identifier)} rel="external">
		View at the Internet Archive
	</a>
</section>
