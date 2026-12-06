<!--
	The gramophone: a playlist of tracks with a waveform for the one playing.
	`concert` mode is the Live Music Archive's hall: the same playlist laid
	out as a setlist, with the taper's notes. With `src` the real <audio> plays.
-->
<script lang="ts">
	import { formatDuration } from '#lib/indexer/format.ts';
	import type { ItemFile } from '#lib/indexer/types.ts';

	interface Props {
		/** One file per track, in order (the MP3 derivatives). */
		tracks: ItemFile[];
		mode?: 'gramophone' | 'concert';
		/** Taper's notes and lineage, for concerts. */
		notes?: string;
		/** URL builder for a track, when wired. */
		srcFor?: (file: ItemFile) => string;
	}

	let { tracks, mode = 'gramophone', notes, srcFor }: Props = $props();

	let current = $state(0);
	let playing = $state(false);
	let position = $state(0);

	const track = $derived(tracks[current]);
	const length = $derived(track?.length ?? 0);
	const totalLength = $derived(tracks.reduce((s, t) => s + (t.length ?? 0), 0));
	const bars = $derived(
		Array.from(
			{ length: 72 },
			(_, i) =>
				18 + Math.abs(Math.sin((current + 1) * 1.7 + i * 0.37) * 60 + Math.sin(i * 1.3) * 18)
		)
	);

	// The second set starts a little past halfway; the last two tracks are the encore.
	const setOf = (i: number) =>
		i >= tracks.length - 2 && tracks.length > 6
			? 'Encore'
			: i < Math.ceil((tracks.length - 2) / 2)
				? 'Set I'
				: 'Set II';

	$effect(() => {
		if (!playing || srcFor) return;
		const t = setInterval(() => {
			if (position + 1 >= length) {
				position = 0;
				current = (current + 1) % tracks.length;
			} else position += 1;
		}, 1000);
		return () => clearInterval(t);
	});

	function play(i: number) {
		current = i;
		position = 0;
		playing = true;
	}
</script>

<div
	class={['grid gap-6', mode === 'concert' && notes ? 'lg:grid-cols-[1fr_18rem]' : '']}
	role="region"
	aria-label={mode === 'concert' ? 'Concert player' : 'Audio player'}
>
	<div class="flex flex-col">
		<!-- Now playing -->
		<div class="nave keyline flex flex-col gap-4 p-5">
			<div class="flex items-center gap-4">
				<button
					type="button"
					onclick={() => (playing = !playing)}
					class="flex size-14 shrink-0 items-center justify-center rounded-full border-2 border-gilt-400 text-gilt-300 hover:bg-gilt-500 hover:text-ink-950"
					aria-label={playing ? 'Pause' : `Play ${track?.title ?? 'track'}`}
				>
					<svg viewBox="0 0 24 24" class="size-6" fill="currentColor" aria-hidden="true">
						{#if playing}<path d="M6 4 H10 V20 H6 Z M14 4 H18 V20 H14 Z" />{:else}<path
								d="M8 4 L20 12 L8 20 Z"
							/>{/if}
					</svg>
				</button>
				<div class="min-w-0">
					<p class="inscription text-[0.6rem] text-gilt-400">
						{mode === 'concert' ? setOf(current) : 'Track'} · {current + 1} of {tracks.length}
					</p>
					<p class="truncate font-serif text-xl text-stone-50">{track?.title ?? track?.name}</p>
				</div>
			</div>
			{#if srcFor && track}
				<audio src={srcFor(track)} controls class="w-full"></audio>
			{:else}
				<div class="flex h-14 items-end gap-[2px]" aria-hidden="true">
					{#each bars as h, i (i)}
						<span
							class={[
								'flex-1 rounded-t-sm',
								i / bars.length <= position / Math.max(length, 1)
									? 'bg-gilt-400'
									: 'bg-stone-500/50'
							]}
							style="height: {h}%"
						></span>
					{/each}
				</div>
				<label class="flex items-center gap-3 font-mono text-xs text-stone-300">
					<span class="sr-only">Position</span>
					<span>{formatDuration(position)}</span>
					<input
						type="range"
						min="0"
						max={length}
						bind:value={position}
						class="flex-1 accent-[var(--color-gilt-500)]"
					/>
					<span>{formatDuration(length)}</span>
				</label>
			{/if}
		</div>

		<!-- Playlist / setlist -->
		<ol class="mt-2 divide-y divide-stone-300 border-y border-stone-300">
			{#each tracks as t, i (t.name)}
				{#if mode === 'concert' && (i === 0 || setOf(i) !== setOf(i - 1))}
					<li
						class="inscription bg-stone-200/60 px-3 py-1.5 text-[0.6rem] text-gilt-700"
						aria-hidden="true"
					>
						{setOf(i)}
					</li>
				{/if}
				<li>
					<button
						type="button"
						onclick={() => play(i)}
						aria-current={i === current ? 'true' : undefined}
						class="flex w-full items-center gap-4 px-3 py-2 text-left hover:bg-stone-200/50 aria-[current=true]:bg-ink-900 aria-[current=true]:text-gilt-300"
					>
						<span class="w-6 text-right font-mono text-xs text-stone-500">{i + 1}</span>
						<span class="flex-1 truncate">{t.title ?? t.name}</span>
						<span class="font-mono text-xs text-stone-500">{formatDuration(t.length ?? 0)}</span>
					</button>
				</li>
			{/each}
		</ol>
		<p class="mt-2 text-right font-mono text-xs text-stone-500">
			Total {formatDuration(totalLength)}
		</p>
	</div>

	{#if mode === 'concert' && notes}
		<aside class="stone border border-stone-300 p-4 text-sm">
			<p class="inscription text-[0.6rem] text-gilt-700">Taper’s notes</p>
			<p class="mt-2 leading-relaxed whitespace-pre-line text-ink-700">{notes}</p>
		</aside>
	{/if}
</div>
