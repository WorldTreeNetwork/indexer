<!--
	The cinema: a screen with curtains of shadow, play controls, captions and a
	choice of derivative. With `src` it is a real <video>; without, a mockup
	of the playing state.
-->
<script lang="ts">
	import { formatBytes, formatDuration } from '#lib/indexer/format.ts';
	import type { ItemFile } from '#lib/indexer/types.ts';

	interface Props {
		title: string;
		/** Playable derivatives (h.264, Ogg, WebM). */
		sources: ItemFile[];
		/** URL of the chosen file, when wired. */
		src?: string;
		poster?: string;
		hasCaptions?: boolean;
	}

	let { title, sources, src, poster, hasCaptions = false }: Props = $props();

	let chosen = $state(0);
	let playing = $state(false);
	let position = $state(0);
	let captions = $state(false);

	const length = $derived(sources[chosen]?.length ?? 0);

	$effect(() => {
		if (!playing || src) return;
		const t = setInterval(() => {
			position = position >= length ? 0 : position + 1;
		}, 1000);
		return () => clearInterval(t);
	});
</script>

<div class="flex flex-col gap-3" role="region" aria-label="Video player">
	<div class="relative overflow-hidden bg-ink-950 shadow-[0_30px_60px_-30px_rgb(0_0_0/0.8)]">
		{#if src}
			<!-- svelte-ignore a11y_media_has_caption -->
			<video {src} {poster} controls class="aspect-video w-full" preload="metadata"></video>
		{:else}
			<div class="relative flex aspect-video w-full items-center justify-center">
				<!-- projector beam and grain -->
				<div
					class="absolute inset-0 bg-[radial-gradient(ellipse_at_center,#3d4766_0%,#10131f_65%,#0a0c14_100%)]"
				></div>
				<div
					class={['absolute inset-0 opacity-20 mix-blend-screen', playing && 'animate-pulse']}
					style="background-image: repeating-linear-gradient(0deg, #fff1 0 1px, transparent 1px 3px)"
				></div>
				<div
					class={[
						'relative flex flex-col items-center gap-3 px-6 text-center',
						!playing && 'pt-44'
					]}
				>
					<p class="inscription text-[0.6rem] text-gilt-400">
						{playing ? 'Now showing' : 'Feature presentation'}
					</p>
					<p class="font-serif text-2xl text-stone-50 sm:text-3xl">{title}</p>
					{#if captions && playing}
						<p class="mt-6 bg-ink-950/80 px-3 py-1 text-sm text-stone-50">
							[ caption track: English ]
						</p>
					{/if}
				</div>
				{#if !playing}
					<button
						type="button"
						onclick={() => (playing = true)}
						class="absolute inset-0 flex items-center justify-center"
						aria-label="Play {title}"
					>
						<span
							class="flex size-20 items-center justify-center rounded-full border-2 border-gilt-400 bg-ink-950/60 text-gilt-300 backdrop-blur"
						>
							<svg viewBox="0 0 24 24" class="ml-1 size-8" fill="currentColor" aria-hidden="true">
								<path d="M7 4 L20 12 L7 20 Z" />
							</svg>
						</span>
					</button>
				{/if}
			</div>
			<!-- control bar -->
			<div
				class="flex items-center gap-3 border-t border-gilt-700/50 bg-ink-900 px-3 py-2 text-stone-200"
			>
				<button
					type="button"
					class="text-gilt-300"
					onclick={() => (playing = !playing)}
					aria-label={playing ? 'Pause' : 'Play'}
				>
					<svg viewBox="0 0 24 24" class="size-5" fill="currentColor" aria-hidden="true">
						{#if playing}<path d="M6 4 H10 V20 H6 Z M14 4 H18 V20 H14 Z" />{:else}<path
								d="M7 4 L20 12 L7 20 Z"
							/>{/if}
					</svg>
				</button>
				<label class="flex flex-1 items-center gap-2">
					<span class="sr-only">Position</span>
					<input
						type="range"
						min="0"
						max={length}
						bind:value={position}
						class="w-full accent-[var(--color-gilt-500)]"
					/>
				</label>
				<span class="font-mono text-xs">{formatDuration(position)} / {formatDuration(length)}</span>
				{#if hasCaptions}
					<button
						type="button"
						class={[
							'border px-1.5 font-mono text-xs',
							captions ? 'border-gilt-300 text-gilt-300' : 'border-stone-500 text-stone-400'
						]}
						aria-pressed={captions}
						onclick={() => (captions = !captions)}
					>
						CC
					</button>
				{/if}
			</div>
		{/if}
	</div>

	{#if sources.length > 1}
		<fieldset class="flex flex-wrap items-center gap-2 text-sm">
			<legend class="sr-only">Version</legend>
			<span class="inscription text-[0.6rem] text-stone-500">Version</span>
			{#each sources as s, i (s.name)}
				<button
					type="button"
					class="viewer-btn"
					aria-pressed={chosen === i}
					onclick={() => (chosen = i)}
				>
					{s.format} · {formatBytes(s.size)}
				</button>
			{/each}
		</fieldset>
	{/if}
</div>
