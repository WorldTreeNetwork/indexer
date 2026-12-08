<!--
	The data room: pick a file, see its first rows (CSV) or its structure
	(JSON). Large and binary files show their schema or member list only.
-->
<script lang="ts">
	import { formatBytes } from '#lib/indexer/format.ts';
	import type { ItemFile } from '#lib/indexer/types.ts';

	interface Props {
		files: ItemFile[];
		/** Header and rows to show for a CSV, when wired; the mockup invents them. */
		preview?: { columns: string[]; rows: string[][] };
		/** A real item: show no invented rows when there is no preview. */
		live?: boolean;
	}

	let { files, preview, live = false }: Props = $props();

	const previewable = (f: ItemFile) =>
		(f.format === 'CSV' && f.size < 64 * 1024 * 1024) ||
		['JSON', 'Parquet', 'Text'].includes(f.format);

	// Open on the first file that can be shown, not a multi-gigabyte archive.
	// svelte-ignore state_referenced_locally
	let chosen = $state(Math.max(0, files.findIndex(previewable)));
	const file = $derived(files[chosen]);

	const sample = $derived(
		preview ?? {
			columns: ['station_id', 'date', 'element', 'value', 'qflag'],
			rows: Array.from({ length: 8 }, (_, i) => [
				`USW000${23234 + i}`,
				`2023-01-${String(i + 1).padStart(2, '0')}`,
				['TMAX', 'TMIN', 'PRCP'][i % 3],
				String(80 + ((i * 37) % 120)),
				i === 5 ? 'S' : ''
			])
		}
	);
</script>

<div class="grid gap-4 md:grid-cols-[16rem_1fr]" role="region" aria-label="Data preview">
	<ul class="border border-stone-300 bg-stone-50 text-sm">
		{#each files as f, i (f.name)}
			<li>
				<button
					type="button"
					onclick={() => (chosen = i)}
					aria-current={i === chosen ? 'true' : undefined}
					class="flex w-full flex-col items-start border-b border-stone-200 px-3 py-2 text-left hover:bg-stone-200/60 aria-[current=true]:bg-ink-900 aria-[current=true]:text-gilt-300"
				>
					<span class="w-full truncate font-mono text-xs">{f.name}</span>
					<span class="text-[0.7rem] opacity-70">{f.format} · {formatBytes(f.size)}</span>
				</button>
			</li>
		{/each}
	</ul>

	<div class="min-w-0 border border-stone-300 bg-stone-50">
		<div class="flex items-center justify-between border-b border-stone-300 px-4 py-2">
			<p class="truncate font-mono text-xs text-ink-700">{file?.name}</p>
			<p class="inscription text-[0.55rem] text-stone-500">{file?.format}</p>
		</div>
		{#if live && !preview}
			<p class="p-4 text-sm text-stone-500 italic">
				Previews of file contents are not wired yet. Download the file from the list below.
			</p>
		{:else if file?.format === 'CSV' && previewable(file)}
			<div class="overflow-x-auto">
				<table class="w-full text-left font-mono text-xs">
					<thead class="bg-stone-200/70 text-ink-700">
						<tr>
							{#each sample.columns as c (c)}<th class="px-3 py-2 font-medium">{c}</th>{/each}
						</tr>
					</thead>
					<tbody>
						{#each sample.rows as row, r (r)}
							<tr class="border-t border-stone-200">
								{#each row as cell, c (c)}<td class="px-3 py-1.5 text-ink-500">{cell}</td>{/each}
							</tr>
						{/each}
					</tbody>
				</table>
			</div>
			<p class="px-4 py-2 text-xs text-stone-500 italic">First {sample.rows.length} rows.</p>
		{:else if file?.format === 'JSON'}
			<pre class="overflow-x-auto p-4 font-mono text-xs leading-relaxed text-ink-700">{`{
  "fields": [
    { "name": "station_id", "type": "string" },
    { "name": "date", "type": "date" },
    { "name": "element", "type": "string" },
    { "name": "value", "type": "integer", "unit": "tenths" }
  ]
}`}</pre>
		{:else if file?.format === 'Parquet'}
			<p class="p-4 text-sm text-ink-700">
				Schema: <code class="font-mono text-xs">
					station_id: string, date: date32, element: string, value: int32, qflag: string
				</code>
			</p>
			<p class="px-4 pb-4 text-sm text-stone-500 italic">
				Rows are read in the browser on request, a row group at a time.
			</p>
		{:else if file?.format === 'Text'}
			<pre class="p-4 font-mono text-xs whitespace-pre-wrap text-ink-700">README

Dataset description, provenance and licence as published.</pre>
		{:else}
			<p class="p-4 text-sm text-stone-500 italic">
				This file is too large or not a previewable format. Download it below.
			</p>
		{/if}
	</div>
</div>
