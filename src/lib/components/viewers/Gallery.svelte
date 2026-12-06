<!--
	The gallery: a hanging of frames, and a lightbox for one. Wired up, the
	lightbox uses deep-zoom tiles for JPEG 2000 originals.
-->
<script lang="ts">
	import { formatBytes } from '#lib/indexer/format.ts';
	import type { ItemFile } from '#lib/indexer/types.ts';

	interface Props {
		title: string;
		/** One file per image, the display derivative (JPEG). */
		images: ItemFile[];
		/** URL builder for an image, when wired. */
		srcFor?: (file: ItemFile) => string;
	}

	let { title, images, srcFor }: Props = $props();

	let open = $state<number | null>(null);
	let zoom = $state(1);

	const hue = (i: number) => (i * 47) % 360;
</script>

{#snippet plate(i: number, big: boolean)}
	{#if srcFor}
		<img src={srcFor(images[i])} alt="{title}, plate {i + 1}" class="size-full object-cover" />
	{:else}
		<div
			class="flex size-full items-end p-3"
			style="background: linear-gradient(160deg, hsl({hue(i)} 25% 72%), hsl({hue(i) +
				30} 20% 38%));"
		>
			<span class={['font-mono text-stone-50/90', big ? 'text-sm' : 'text-[0.6rem]']}>
				Plate {i + 1}
			</span>
		</div>
	{/if}
{/snippet}

<div role="region" aria-label="Image gallery">
	<ul class="grid grid-cols-2 gap-4 sm:grid-cols-3">
		{#each images as img, i (img.name)}
			<li>
				<button
					type="button"
					onclick={() => {
						open = i;
						zoom = 1;
					}}
					class="group block w-full bg-[#3a2a1c] p-2 shadow-md"
					aria-label="Open plate {i + 1}"
				>
					<span
						class="block aspect-[4/3] overflow-hidden border border-gilt-600/50 transition-transform group-hover:scale-[1.02]"
					>
						{@render plate(i, false)}
					</span>
				</button>
				<p class="mt-1 truncate font-mono text-[0.65rem] text-stone-500">
					{img.name} · {formatBytes(img.size)}
				</p>
			</li>
		{/each}
	</ul>

	{#if open !== null}
		<div class="nave keyline mt-6 p-4" role="dialog" aria-label="Plate {open + 1}">
			<div class="flex items-center justify-between gap-3">
				<p class="inscription text-xs text-gilt-300">Plate {open + 1} of {images.length}</p>
				<div class="flex gap-2">
					<button
						type="button"
						class="viewer-btn"
						onclick={() => (open = Math.max(0, (open ?? 0) - 1))}
						disabled={open === 0}
					>
						‹
					</button>
					<button type="button" class="viewer-btn" onclick={() => (zoom = Math.min(4, zoom * 1.5))}>
						Zoom in
					</button>
					<button
						type="button"
						class="viewer-btn"
						onclick={() => (zoom = Math.max(1, zoom / 1.5))}
						disabled={zoom === 1}
					>
						Zoom out
					</button>
					<button
						type="button"
						class="viewer-btn"
						onclick={() => (open = Math.min(images.length - 1, (open ?? 0) + 1))}
						disabled={open === images.length - 1}
					>
						›
					</button>
					<button type="button" class="viewer-btn" onclick={() => (open = null)}>Close</button>
				</div>
			</div>
			<div class="mt-4 aspect-[4/3] overflow-auto bg-ink-950">
				<div
					class="origin-top-left transition-transform"
					style="width: {zoom * 100}%; height: {zoom * 100}%;"
				>
					{@render plate(open, true)}
				</div>
			</div>
		</div>
	{/if}
</div>
