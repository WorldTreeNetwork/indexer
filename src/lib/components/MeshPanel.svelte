<!--
	This browser as a peer: it holds pieces of the catalogue and shares them
	with other readers, so the server only seeds what nobody else has.
-->
<script lang="ts">
	import { formatBytes, formatCount } from '#lib/indexer/format.ts';
	import type { MeshStatus } from '#lib/indexer/types.ts';

	interface Props {
		status: MeshStatus;
		onjoin?: () => void;
		onleave?: () => void;
		/** `full` on the ledger page; `inline` as a strip. */
		variant?: 'full' | 'inline';
	}

	let { status, onjoin, onleave, variant = 'full' }: Props = $props();

	const fromPeers = $derived(Math.max(0, status.bytesDown - status.bytesFromSeed));
	const share = $derived(
		status.bytesDown === 0 ? 0 : Math.round((fromPeers / status.bytesDown) * 100)
	);
	const stateLabel = $derived(
		status.state === 'joined'
			? 'Sharing'
			: status.state === 'connecting'
				? 'Finding peers…'
				: 'Not sharing'
	);
</script>

<section
	class={['nave keyline text-stone-100', variant === 'full' ? 'p-6' : 'px-5 py-4']}
	aria-label="Your browser in the mesh"
>
	<div class="flex flex-wrap items-center justify-between gap-4">
		<div class="flex items-center gap-3">
			<span
				class={[
					'size-3 rounded-full',
					status.state === 'joined' && 'bg-verdigris-600 shadow-[0_0_0_4px_rgb(63_116_104/0.3)]',
					status.state === 'connecting' && 'animate-pulse bg-gilt-400',
					status.state === 'off' && 'border border-stone-400'
				]}
				aria-hidden="true"
			></span>
			<div>
				<p class="inscription text-sm text-gilt-300">The reading room mesh</p>
				<p class="text-sm text-stone-300" role="status">{stateLabel}</p>
			</div>
		</div>
		{#if status.state === 'off'}
			<button
				type="button"
				onclick={onjoin}
				class="inscription border border-gilt-500 bg-gilt-500 px-4 py-2 text-xs text-ink-950 hover:bg-gilt-300"
			>
				Join and share
			</button>
		{:else}
			<button
				type="button"
				onclick={onleave}
				class="inscription border border-stone-400 px-4 py-2 text-xs text-stone-200 hover:border-gilt-300 hover:text-gilt-300"
			>
				Leave
			</button>
		{/if}
	</div>

	{#if variant === 'full'}
		<dl class="mt-6 grid grid-cols-2 gap-px bg-gilt-700/40 sm:grid-cols-4">
			{#each [['Peers', formatCount(status.peers)], ['Pieces held', formatCount(status.chunksHeld)], ['Shared up', formatBytes(status.bytesUp)], ['From readers', `${share}%`]] as [label, value] (label)}
				<div class="flex flex-col-reverse bg-ink-900 px-4 py-4">
					<dt class="inscription mt-1 text-[0.6rem] text-stone-400">{label}</dt>
					<dd class="font-display text-2xl text-stone-50">{value}</dd>
				</div>
			{/each}
		</dl>
		<p class="mt-4 text-sm leading-relaxed text-stone-300">
			Sharing holds pieces of the catalogue in this tab and passes them to other readers over
			WebRTC. Every piece is checked against the signed manifest before it is used. The library
			sends a piece itself only when no reader has it. Other peers can see your IP address while you
			share.
		</p>
	{/if}
</section>
