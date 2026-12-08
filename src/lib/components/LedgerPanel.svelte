<!--
	The catalogue's register: which signed edition is being served, how big
	it is, and who signed it.
-->
<script lang="ts">
	import { formatBytes, formatCount } from '#lib/indexer/format.ts';
	import type { Ledger } from '#lib/indexer/types.ts';
	import Hash from './Hash.svelte';

	interface Props {
		ledger: Ledger;
		/** `full` lists keys and hashes; `summary` is the four figures only. */
		variant?: 'full' | 'summary';
	}

	let { ledger, variant = 'full' }: Props = $props();

	const signed = $derived(
		new Date(ledger.signedAt).toLocaleString('en-US', {
			dateStyle: 'long',
			timeStyle: 'short',
			timeZone: 'UTC'
		}) + ' UTC'
	);

	const figures = $derived([
		['Catalogue entries', formatCount(ledger.records)],
		['Edition', `No. ${formatCount(ledger.sequence)}`],
		['Segments', formatCount(ledger.segments)],
		['Size of the catalogue', formatBytes(ledger.bytes)]
	]);
</script>

<section aria-label="Catalogue register">
	<dl class="grid grid-cols-2 border-y border-gilt-600/50 md:grid-cols-4">
		{#each figures as [label, value], i (label)}
			<div
				class={[
					'flex flex-col-reverse items-center px-3 text-center',
					variant === 'summary' ? 'py-2.5' : 'py-5',
					i > 0 && 'md:border-l md:border-gilt-600/30'
				]}
			>
				<dt
					class={[
						'inscription text-[0.6rem] text-stone-500',
						variant === 'summary' ? 'mt-1' : 'mt-2'
					]}
				>
					{label}
				</dt>
				<dd
					class={[
						'font-display text-ink-900',
						variant === 'summary' ? 'text-xl sm:text-2xl' : 'text-2xl sm:text-3xl'
					]}
				>
					{value}
				</dd>
			</div>
		{/each}
	</dl>

	{#if variant === 'full'}
		<dl class="mt-6 grid gap-x-8 gap-y-3 text-sm sm:grid-cols-[auto_1fr]">
			<dt class="text-stone-500">Signed</dt>
			<dd>{signed}</dd>
			<dt class="text-stone-500">Manifest id</dt>
			<dd><Hash value={ledger.manifestId} label="manifest id" /></dd>
			<dt class="text-stone-500">Publisher key</dt>
			<dd><Hash value={ledger.publisherKey} label="publisher key" /></dd>
			<dt class="text-stone-500">Pieces</dt>
			<dd>
				{formatCount(ledger.chunks)} × {formatBytes(ledger.chunkSize)}, each verified against the
				signed manifest
			</dd>
			{#if ledger.indexInfohash}
				<dt class="text-stone-500">Catalogue torrent</dt>
				<dd><Hash value={ledger.indexInfohash} label="catalogue infohash" /></dd>
			{/if}
		</dl>
	{/if}
</section>
