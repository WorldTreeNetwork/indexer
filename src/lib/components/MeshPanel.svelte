<!--
	A preview of this browser as a peer. The figures are made up. Nothing
	here joins a mesh or contacts another reader.
-->
<script lang="ts">
	import { formatBytes, formatCount } from '#lib/indexer/format.ts';
	import type { MeshStatus } from '#lib/indexer/types.ts';

	interface Props {
		status: MeshStatus;
		onpreview?: () => void;
		onstop?: () => void;
		/** `full` on the ledger page; `inline` as a strip. */
		variant?: 'full' | 'inline';
	}

	let { status, onpreview, onstop, variant = 'full' }: Props = $props();

	const fromPeers = $derived(Math.max(0, status.bytesDown - status.bytesFromSeed));
	const share = $derived(
		status.bytesDown === 0 ? 0 : Math.round((fromPeers / status.bytesDown) * 100)
	);
	const stateLabel = $derived(
		status.state === 'joined'
			? 'Preview running'
			: status.state === 'connecting'
				? 'Starting the preview…'
				: 'Not previewing'
	);
</script>

<section
	class={[
		'border border-dashed border-stone-400 text-ink-700',
		variant === 'full' ? 'stone p-6' : 'bg-stone-100 px-5 py-4'
	]}
	aria-label="Coming soon. A preview of the reading room mesh. These figures are not live."
>
	<div class="flex flex-wrap items-center justify-between gap-4">
		<div class="flex items-center gap-3">
			<span
				class={[
					'size-3 rounded-full border border-stone-400',
					status.state === 'off' ? 'bg-transparent' : 'bg-stone-400'
				]}
				aria-hidden="true"
			></span>
			<div>
				<p class="inscription text-[0.6rem] text-ink-800">Coming soon</p>
				<p class="inscription text-sm text-stone-500">The reading room mesh</p>
				<p class="text-sm text-stone-500" role="status">{stateLabel}</p>
			</div>
		</div>
		{#if status.state === 'off'}
			<button
				type="button"
				onclick={onpreview}
				class="inscription border border-stone-400 px-4 py-2 text-xs text-stone-600 hover:border-ink-800 hover:text-ink-800"
			>
				Preview
			</button>
		{:else}
			<button
				type="button"
				onclick={onstop}
				class="inscription border border-stone-400 px-4 py-2 text-xs text-stone-600 hover:border-ink-800 hover:text-ink-800"
			>
				Stop preview
			</button>
		{/if}
	</div>

	<p class="mt-4 text-sm text-ink-700">These figures are a preview and are not live.</p>
	<p class="sr-only">Preview does not join a mesh or contact another reader.</p>

	{#if variant === 'full'}
		<dl class="mt-6 grid grid-cols-2 gap-px bg-stone-300 opacity-70 sm:grid-cols-4">
			{#each [['Peers', formatCount(status.peers)], ['Pieces held', formatCount(status.chunksHeld)], ['Shared up', formatBytes(status.bytesUp)], ['From readers', `${share}%`]] as [label, value] (label)}
				<div class="flex flex-col-reverse bg-stone-100 px-4 py-4">
					<dt class="inscription mt-1 text-[0.6rem] text-stone-500">{label}</dt>
					<dd class="font-display text-2xl text-stone-500">{value}</dd>
				</div>
			{/each}
		</dl>
		<p class="text-ink-600 mt-4 text-sm leading-relaxed">
			Readers' devices and home servers on the Lightning Mesh will hold verified pieces of the
			catalogue and pass them to each other, so the library serves less itself.
		</p>
	{/if}
</section>
