<!--
	One catalogue card in the results: what the index knows about an item
	(title, identifier, type, size, collections, infohash) and its magnet.
-->
<script lang="ts">
	import { thumbUrl } from '#lib/indexer/archive.ts';
	import { formatBytes, magnetUri } from '#lib/indexer/format.ts';
	import { mediatypeInfo } from '#lib/indexer/mediatypes.ts';
	import { itemHref } from '#lib/indexer/search-url.ts';
	import type { LibraryContext } from '#lib/indexer/catalog.ts';
	import type { IndexRecord } from '#lib/indexer/types.ts';
	import Hash from './Hash.svelte';
	import MediaGlyph from './MediaGlyph.svelte';

	interface Props {
		record: IndexRecord;
		context?: LibraryContext;
		/** Ordinal in the whole result list, shown in the margin. */
		ordinal?: number;
	}

	let { record, ordinal, context }: Props = $props();

	const info = $derived(mediatypeInfo(record.mediatype));
	const href = $derived(itemHref(record.identifier));
</script>

<article
	class="group grid grid-cols-[2.5rem_1fr] gap-x-4 border-b border-stone-300 py-5 sm:grid-cols-[3rem_1fr_auto]"
>
	<div class="flex flex-col items-center gap-2 pt-1 text-gilt-600">
		{#key record.identifier}
			<img
				src={thumbUrl(record.identifier)}
				alt=""
				loading="lazy"
				width="48"
				height="64"
				class="h-16 w-full object-contain"
				onerror={(event) => {
					event.currentTarget.setAttribute('hidden', '');
				}}
			/>
		{/key}
		<MediaGlyph mediatype={record.mediatype} class="size-8" />
		{#if ordinal !== undefined}
			<span class="font-mono text-[0.65rem] text-stone-500">{ordinal}</span>
		{/if}
	</div>

	<div class="min-w-0">
		<h3 class="text-xl leading-snug">
			<a {href} class="text-ink-900 decoration-gilt-500 underline-offset-4 group-hover:underline">
				{record.title}
			</a>
		</h3>
		<p class="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1 text-sm text-ink-500">
			<span class="inscription text-[0.65rem] text-gilt-700">{info.label}</span>
			<span aria-hidden="true" class="text-stone-400">◆</span>
			<span>{formatBytes(record.size)}</span>
			<span aria-hidden="true" class="text-stone-400">◆</span>
			<code class="font-mono text-xs">{record.identifier}</code>
		</p>
		{#if context && context.identifier === record.identifier}
			<div class="mt-2 text-sm text-ink-500">
				<p class="inscription text-[0.65rem]">Archive metadata · unsigned</p>
				{#if context.metadata === 'bound'}
					<p>
						{context.creators.join(', ')}{context.creators_truncated ? ' …' : ''}{context.year
							? ` · ${context.year}`
							: ''}{context.languages.length ? ` · ${context.languages.join(', ')}` : ''}
					</p>
					{#if !context.creators.length && !context.year && !context.languages.length}<p>
							Edition metadata unavailable.
						</p>{/if}
				{:else}<p>Edition metadata unavailable.</p>{/if}
				<p>
					{context.tier === 'weak' ? 'Weaker match. ' : ''}{#each context.matched as match, i (i)}{i
							? '; '
							: ''}“{match.term}”: {match.fields.length
							? match.fields.join(', ')
							: 'not matched'}{/each}
				</p>
			</div>
		{/if}
		{#if record.collections.length}
			<p class="mt-1 text-sm text-ink-500 italic">
				In {#each record.collections as collection, i (i)}{#if i > 0},
					{/if}<a
						href={itemHref(collection)}
						class="underline decoration-gilt-500 underline-offset-4 hover:text-ink-900 focus-visible:outline-2 focus-visible:outline-offset-2"
					>
						{collection}
					</a>{/each}
			</p>
		{/if}
		<p class="mt-2 hidden text-sm sm:block">
			<span class="text-stone-500">btih</span>
			<Hash value={record.infohash} label="infohash" />
		</p>
	</div>

	<div class="col-start-2 mt-3 flex gap-2 sm:col-start-3 sm:mt-0 sm:flex-col sm:items-end">
		<a
			{href}
			class="inscription border border-ink-800 px-3 py-1.5 text-[0.65rem] text-ink-800 hover:bg-ink-800 hover:text-gilt-300"
		>
			Open
		</a>
		<a
			rel="external"
			href={magnetUri(record.infohash, record.title, record.identifier)}
			class="inscription border border-gilt-600 px-3 py-1.5 text-[0.65rem] text-gilt-700 hover:bg-gilt-500 hover:text-ink-950"
		>
			Magnet
		</a>
	</div>
</article>
