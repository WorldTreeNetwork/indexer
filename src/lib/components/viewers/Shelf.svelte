<!-- A collection's shelf: its member items as spines, each opening that item. -->
<script lang="ts">
	import { resolve } from '$app/paths';
	import type { IndexRecord } from '#lib/indexer/types.ts';
	import MediaGlyph from '../MediaGlyph.svelte';

	interface Props {
		members: IndexRecord[];
		/** Members beyond those shown, for the "and N more" line. */
		more?: number;
	}

	let { members, more = 0 }: Props = $props();
</script>

<div role="region" aria-label="Collection members">
	{#if members.length === 0}
		<p class="border border-dashed border-stone-400 p-6 text-center text-ink-500 italic">
			This shelf is empty in the catalogue.
		</p>
	{:else}
		<ul class="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
			{#each members as m (m.identifier)}
				<li>
					<a
						href={resolve('/item/[identifier]', { identifier: m.identifier })}
						class="group stone flex h-full items-start gap-3 border border-l-4 border-stone-300 border-l-gilt-600 p-3 hover:border-gilt-500"
					>
						<MediaGlyph mediatype={m.mediatype} class="mt-0.5 size-6 shrink-0 text-gilt-600" />
						<span class="min-w-0">
							<span class="block leading-snug text-ink-900 group-hover:underline">{m.title}</span>
							<span class="block truncate font-mono text-[0.65rem] text-stone-500">
								{m.identifier}
							</span>
						</span>
					</a>
				</li>
			{/each}
		</ul>
		{#if more > 0}
			<p class="mt-3 text-sm text-ink-500 italic">and {more} more on this shelf.</p>
		{/if}
	{/if}
</div>
