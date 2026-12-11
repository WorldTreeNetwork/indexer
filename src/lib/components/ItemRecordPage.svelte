<script lang="ts">
	import { resolve } from '$app/paths';
	import FileTable from '#lib/components/FileTable.svelte';
	import Hash from '#lib/components/Hash.svelte';
	import MediaGlyph from '#lib/components/MediaGlyph.svelte';
	import SwarmPanel from '#lib/components/SwarmPanel.svelte';
	import MediaViewer from '#lib/components/viewers/MediaViewer.svelte';
	import { formatBytes } from '#lib/indexer/format.ts';
	import { mediatypeInfo } from '#lib/indexer/mediatypes.ts';
	import { itemPageUrl } from '#lib/indexer/archive.ts';
	import { searchHref } from '#lib/indexer/search-url.ts';
	import type { IndexRecord, ItemDetail } from '#lib/indexer/types.ts';
	import type { ArchiveExtras } from '#lib/indexer/archive.ts';
	type Enrichment = {
		detail: ItemDetail;
		extras: ArchiveExtras;
		members: IndexRecord[];
		membersTotal: number;
	};

	let { record, enrichment }: { record: IndexRecord; enrichment: Promise<Enrichment> } = $props();
	let enriched = $state<Enrichment | null>(null);
	let failed = $state(false);
	$effect(() => {
		let current = true;
		enriched = null;
		failed = false;
		enrichment.then(
			(value) => {
				if (current) enriched = value;
			},
			() => {
				if (current) failed = true;
			}
		);
		return () => {
			current = false;
		};
	});

	const detail = $derived(enriched?.detail ?? { ...record, description: '', files: [] });
	const info = $derived(mediatypeInfo(detail.mediatype));
	const archiveUrl = $derived(itemPageUrl(detail.identifier));
</script>

<svelte:head>
	<title>{detail.title} · WorldTree</title>
	<meta name="description" content={detail.description.slice(0, 300)} />
</svelte:head>

<!-- Title block -->
<div class="nave border-b border-gilt-600/40">
	<div class="mx-auto max-w-6xl px-4 pt-6 pb-10 sm:px-8">
		<nav aria-label="Breadcrumb" class="text-xs text-stone-400">
			<ol class="flex flex-wrap items-center gap-2">
				<li><a class="hover:text-gilt-300" href={resolve('/search')}>Catalogue</a></li>
				<li aria-hidden="true">›</li>
				<li>
					<a class="hover:text-gilt-300" href={searchHref({ q: '', mediatype: detail.mediatype })}>
						{info.label}
					</a>
				</li>
				<li aria-hidden="true">›</li>
				<li class="font-mono text-stone-300" aria-current="page">{detail.identifier}</li>
			</ol>
		</nav>
		<div class="mt-6 flex items-start gap-5">
			<span
				class="hidden size-16 shrink-0 items-center justify-center rounded-full border border-gilt-500/60 text-gilt-300 sm:flex"
			>
				<MediaGlyph mediatype={detail.mediatype} class="size-8" />
			</span>
			<div class="min-w-0">
				<p class="inscription text-xs text-gilt-400">{info.label}</p>
				<h1 class="mt-1 font-serif text-3xl leading-tight text-stone-50 sm:text-5xl">
					{detail.title}
				</h1>
				{#if detail.creator || detail.date}
					<p class="mt-3 text-lg text-stone-300 italic">
						{detail.creator ?? ''}{detail.creator && detail.date ? ', ' : ''}{detail.date ?? ''}
					</p>
				{/if}
			</div>
		</div>
	</div>
</div>

<!-- The reading room -->
<section class="stone border-b border-stone-300" aria-label="View this item">
	<div class="mx-auto max-w-6xl px-4 py-10 sm:px-8">
		{#if enriched && !enriched.extras.unavailable}
			<MediaViewer
				{detail}
				members={enriched?.members ?? []}
				membersTotal={enriched?.membersTotal}
				extras={enriched?.extras}
			/>
		{:else}
			<p role="status">
				{failed || enriched?.extras.unavailable
					? 'Archive details could not be loaded.'
					: 'Loading Archive details…'}
			</p>
		{/if}
		<p class="mt-4 text-center text-xs text-stone-500 italic">
			Media streams from the Internet Archive.
		</p>
	</div>
</section>

<div class="mx-auto grid max-w-6xl gap-10 px-4 py-12 sm:px-8 lg:grid-cols-[1fr_20rem]">
	<div class="min-w-0 space-y-12">
		<section aria-labelledby="about">
			<h2 id="about" class="inscription text-sm text-ink-800">About this item</h2>
			<div class="deco-rule mt-2 text-[0.5rem]" aria-hidden="true">◆</div>
			<p class="mt-4 max-w-prose text-lg leading-relaxed whitespace-pre-line text-ink-800">
				{detail.description ||
					(enriched?.extras?.unavailable
						? 'Archive details could not be loaded.'
						: enriched?.extras?.missing
							? 'The Internet Archive has no description for this item.'
							: enriched
								? 'No description.'
								: failed
									? 'Archive details could not be loaded.'
									: 'Loading Archive details…')}
			</p>
		</section>

		<section aria-labelledby="record" class="grid gap-8 md:grid-cols-2">
			<div>
				<h2 id="record" class="inscription text-sm text-ink-800">In the catalogue</h2>
				<p class="mt-1 text-xs text-stone-500 italic">The six fields the index holds, signed.</p>
				<dl class="mt-4 grid grid-cols-[auto_1fr] gap-x-4 gap-y-2 text-sm">
					<dt class="text-stone-500">Identifier</dt>
					<dd class="font-mono text-xs break-all">{detail.identifier}</dd>
					<dt class="text-stone-500">Title</dt>
					<dd>{detail.title}</dd>
					<dt class="text-stone-500">Media type</dt>
					<dd>{detail.mediatype || '(none)'}</dd>
					<dt class="text-stone-500">Size</dt>
					<dd>{formatBytes(detail.size)}</dd>
					<dt class="text-stone-500">Collections</dt>
					<dd>{detail.collections.join(', ') || '—'}</dd>
					<dt class="text-stone-500">Infohash</dt>
					<dd><Hash value={detail.infohash} label="infohash" /></dd>
				</dl>
			</div>
			<div>
				<h2 class="inscription text-sm text-ink-800">From the archive</h2>
				<p class="mt-1 text-xs text-stone-500 italic">
					Fetched from archive.org, not part of the catalogue.
				</p>
				<dl class="mt-4 grid grid-cols-[auto_1fr] gap-x-4 gap-y-2 text-sm">
					<dt class="text-stone-500">Creator</dt>
					<dd>{detail.creator ?? '—'}</dd>
					<dt class="text-stone-500">Date</dt>
					<dd>{detail.date ?? '—'}</dd>
					<dt class="text-stone-500">Language</dt>
					<dd>{detail.language ?? '—'}</dd>
					<dt class="text-stone-500">Files</dt>
					<dd>{detail.files.length}</dd>
				</dl>
			</div>
		</section>

		{#if detail.mediatype !== 'collection'}
			<section aria-labelledby="files">
				<h2 id="files" class="inscription mb-4 text-sm text-ink-800">Files</h2>
				<FileTable identifier={detail.identifier} files={detail.files} />
			</section>
		{/if}
	</div>

	<aside class="space-y-6">
		{#if detail.mediatype !== 'collection'}
			<SwarmPanel {record} extras={enriched?.extras} />
		{/if}
		{#if detail.mediatype === 'collection'}
			<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- archive.org item page -->
			<a
				href={archiveUrl}
				rel="external"
				class="inscription block border border-ink-800 px-4 py-3 text-center text-xs text-ink-800 hover:bg-ink-800 hover:text-gilt-300"
			>
				View at the Internet Archive
			</a>
		{/if}
	</aside>
</div>
