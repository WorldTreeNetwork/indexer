<!--
	Every file of an item: name, format, size, which original it derives from,
	and a download link to archive.org.
-->
<script lang="ts">
	import { formatBytes, formatDuration } from '#lib/indexer/format.ts';
	import type { ItemFile } from '#lib/indexer/types.ts';

	interface Props {
		identifier: string;
		files: ItemFile[];
	}

	let { identifier, files }: Props = $props();

	let showDerived = $state(true);
	const shown = $derived(showDerived ? files : files.filter((f) => !f.original));
	const total = $derived(files.reduce((s, f) => s + f.size, 0));
	const url = (f: ItemFile) =>
		`https://archive.org/download/${encodeURIComponent(identifier)}/${f.name.split('/').map(encodeURIComponent).join('/')}`;
</script>

<div>
	<div class="flex flex-wrap items-center justify-between gap-2 pb-2">
		<p class="text-sm text-ink-500">{files.length} files · {formatBytes(total)}</p>
		<label class="flex items-center gap-2 text-sm text-ink-500">
			<input
				type="checkbox"
				bind:checked={showDerived}
				class="border-stone-400 text-ink-800 focus:ring-gilt-500"
			/>
			Show derived files
		</label>
	</div>
	{#if files.length === 0}
		<p class="border-y border-stone-300 py-4 text-sm text-ink-500 italic">
			No files. A collection holds other items.
		</p>
	{:else}
		<div class="overflow-x-auto border-y border-stone-300">
			<table class="w-full text-left text-sm">
				<thead>
					<tr class="inscription text-[0.6rem] text-stone-500">
						<th class="py-2 pr-4 font-normal">File</th>
						<th class="py-2 pr-4 font-normal">Format</th>
						<th class="py-2 pr-4 text-right font-normal">Size</th>
						<th class="py-2 font-normal"><span class="sr-only">Download</span></th>
					</tr>
				</thead>
				<tbody>
					{#each shown as f (f.name)}
						<tr class="border-t border-stone-200">
							<td class="max-w-[22rem] py-1.5 pr-4">
								<span class="block truncate font-mono text-xs text-ink-700" title={f.name}>
									{f.name}
								</span>
								{#if f.original}<span class="block text-[0.7rem] text-stone-500 italic">
										derived from {f.original}
									</span>{/if}
							</td>
							<td class="py-1.5 pr-4 whitespace-nowrap text-ink-500">
								{f.format}{#if f.length}<span class="text-stone-500">
										· {formatDuration(f.length)}
									</span>{/if}
							</td>
							<td class="py-1.5 pr-4 text-right font-mono text-xs whitespace-nowrap text-ink-500">
								{formatBytes(f.size)}
							</td>
							<td class="py-1.5 text-right">
								<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- archive.org download -->
								<a
									href={url(f)}
									rel="external"
									class="inscription text-[0.6rem] text-gilt-700 hover:underline"
								>
									Download
								</a>
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	{/if}
</div>
