<!--
	Two-page spread over page images. In the mockup the pages are typeset
	placeholders; wired up, each page is an image from the item's JP2 zip.
-->
<script lang="ts">
	interface Props {
		title: string;
		creator?: string;
		/** Total pages in the book. */
		pages?: number;
		/** Page images, when wired. Index 0 is page 1. */
		pageImages?: string[];
	}

	let { title, creator, pages = 214, pageImages = [] }: Props = $props();

	// Left page of the open spread; 0 is the cover shown alone.
	let spread = $state(0);
	let zoomed = $state(false);

	const leftPage = $derived(spread === 0 ? 0 : spread * 2 - 1);
	const rightPage = $derived(spread === 0 ? 1 : spread * 2);
	const lastSpread = $derived(Math.ceil(pages / 2));

	function go(delta: number) {
		spread = Math.min(lastSpread, Math.max(0, spread + delta));
	}

	function onkey(e: KeyboardEvent) {
		if (e.key === 'ArrowRight') go(1);
		if (e.key === 'ArrowLeft') go(-1);
	}

	const lines = (seed: number) =>
		Array.from({ length: 18 }, (_, i) => 70 + ((seed * 7 + i * 13) % 30));
</script>

{#snippet page(n: number, side: 'left' | 'right')}
	<div
		class={[
			'relative aspect-[5/7] w-full overflow-hidden bg-[#f8f1df] shadow-inner',
			side === 'left' ? 'rounded-l-sm border-r border-stone-300' : 'rounded-r-sm'
		]}
	>
		{#if pageImages[n - 1]}
			<img src={pageImages[n - 1]} alt="Page {n}" class="size-full object-contain" />
		{:else if n === 1}
			<div class="flex h-full flex-col items-center justify-center gap-4 p-6 text-center">
				<p class="inscription text-[0.6rem] text-stone-500">Title page</p>
				<p class="font-serif text-xl leading-tight text-ink-900 sm:text-2xl">{title}</p>
				{#if creator}<p class="text-sm text-ink-500 italic">by {creator}</p>{/if}
				<div class="deco-rule w-2/3 text-xs">◆</div>
			</div>
		{:else if n > 0 && n <= pages}
			<div class="flex h-full flex-col gap-1.5 p-[9%]">
				{#if n % 9 === 3}
					<p class="inscription mb-3 text-center text-[0.6rem] text-stone-600">
						Chapter {Math.ceil(n / 9)}
					</p>
				{/if}
				{#each lines(n) as w, i (i)}
					<span class="h-[0.35rem] rounded-full bg-stone-400/45" style="width: {w}%"></span>
				{/each}
				<span class="mt-auto text-center font-mono text-[0.6rem] text-stone-500">{n}</span>
			</div>
		{/if}
	</div>
{/snippet}

<div class="flex flex-col gap-4" role="region" aria-label="Book reader">
	<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
	<div
		role="application"
		aria-roledescription="book"
		tabindex="0"
		onkeydown={onkey}
		class="mx-auto w-full rounded-sm bg-[#3a2a1c] p-3 shadow-[0_20px_40px_-20px_rgb(0_0_0/0.6)] sm:p-5"
		style="max-width: {zoomed ? '100%' : '54rem'}"
		aria-label="Pages {leftPage || 'cover'} and {rightPage}. Use the arrow keys to turn."
	>
		{#if spread === 0}
			<div class="mx-auto w-1/2">{@render page(1, 'right')}</div>
		{:else}
			<div class="grid grid-cols-2">
				{@render page(leftPage, 'left')}
				{@render page(rightPage, 'right')}
			</div>
		{/if}
	</div>

	<div class="flex flex-wrap items-center justify-center gap-3 text-sm">
		<button type="button" class="viewer-btn" onclick={() => go(-1)} disabled={spread === 0}>
			‹ Previous
		</button>
		<label class="flex items-center gap-2 font-mono text-xs text-ink-500">
			<span class="sr-only">Spread</span>
			<input
				type="range"
				min="0"
				max={lastSpread}
				bind:value={spread}
				class="w-40 accent-[var(--color-gilt-600)] sm:w-64"
			/>
			<span>
				{spread === 0 ? 'Cover' : `pp. ${leftPage}–${Math.min(rightPage, pages)}`} / {pages}
			</span>
		</label>
		<button type="button" class="viewer-btn" onclick={() => go(1)} disabled={spread === lastSpread}>
			Next ›
		</button>
		<button
			type="button"
			class="viewer-btn"
			aria-pressed={zoomed}
			onclick={() => (zoomed = !zoomed)}
		>
			{zoomed ? 'Fit' : 'Enlarge'}
		</button>
	</div>
</div>
