<script lang="ts">
	import { resolve } from '$app/paths';
	import MediaGlyph from '#lib/components/MediaGlyph.svelte';
	import { MEDIATYPES, VIEWERS } from '#lib/indexer/mediatypes.ts';
	import { RECORDS } from '#lib/indexer/mock.ts';

	const formatCount = MEDIATYPES.reduce((n, m) => n + m.formats.length, 0);
	const mocked = VIEWERS.filter((v) => v.mocked).length;
	const viewerLabel = (kind: string) => VIEWERS.find((v) => v.kind === kind)?.label ?? kind;
	const viewerMocked = (kind: string) => VIEWERS.find((v) => v.kind === kind)?.mocked ?? false;
	const example = (id: string) => RECORDS.find((r) => r.mediatype === id);
	const via = {
		native: 'In the browser',
		library: 'Through a viewer library',
		download: 'Download only'
	};
</script>

<svelte:head>
	<title>Every kind of media · WorldTree</title>
</svelte:head>

<div class="nave border-b border-gilt-600/40">
	<div class="mx-auto max-w-6xl px-4 py-12 sm:px-8">
		<p class="inscription text-xs text-gilt-400">Coverage</p>
		<h1 class="mt-2 font-serif text-4xl text-stone-50 sm:text-5xl">
			Every kind of media, and how it is shown
		</h1>
		<p class="mt-4 max-w-2xl text-lg text-stone-300">
			The catalogue holds {MEDIATYPES.length} media types. Between them the archive keeps {formatCount}
			formats that matter. This page is the checklist: each format and the viewer that shows it.
		</p>
		<dl class="mt-8 flex flex-wrap gap-x-10 gap-y-4">
			{#each [['Media types', MEDIATYPES.length], ['Formats', formatCount], ['Viewers in the mockup', `${mocked} of ${VIEWERS.length}`]] as [k, v] (k)}
				<div class="flex flex-col-reverse">
					<dt class="inscription mt-1 text-[0.6rem] text-stone-400">{k}</dt>
					<dd class="font-display text-3xl text-gilt-300">{v}</dd>
				</div>
			{/each}
		</dl>
	</div>
</div>

<section class="mx-auto max-w-6xl px-4 pt-12 sm:px-8" aria-labelledby="viewers">
	<h2 id="viewers" class="inscription text-lg text-ink-900">The reading rooms</h2>
	<ul class="mt-6 grid border-t border-l border-stone-300 sm:grid-cols-2 lg:grid-cols-3">
		{#each VIEWERS as v (v.kind)}
			<li class="stone flex flex-col gap-1 border-r border-b border-stone-300 p-5">
				<div class="flex items-center justify-between gap-3">
					<p class="inscription text-sm text-ink-900">{v.label}</p>
					<span
						class={[
							'inscription border px-1.5 py-0.5 text-[0.55rem]',
							v.mocked
								? 'border-verdigris-600 text-verdigris-600'
								: 'border-stone-400 text-stone-500'
						]}
					>
						{v.mocked ? 'Mocked' : 'Planned'}
					</span>
				</div>
				<p class="text-sm text-ink-500">{v.summary}</p>
			</li>
		{/each}
	</ul>
</section>

<div class="mx-auto max-w-6xl space-y-14 px-4 pt-14 sm:px-8">
	{#each MEDIATYPES as m (m.slug)}
		{@const ex = example(m.id)}
		<section id={m.slug} aria-labelledby="h-{m.slug}" class="scroll-mt-6">
			<div class="flex flex-wrap items-end justify-between gap-4 border-b-2 border-ink-900 pb-3">
				<div class="flex items-center gap-4">
					<MediaGlyph mediatype={m.id} class="size-10 text-gilt-600" />
					<div>
						<h2 id="h-{m.slug}" class="inscription text-xl text-ink-900">{m.label}</h2>
						<p class="font-mono text-xs text-stone-500">
							mediatype: {m.id === '' ? '(empty)' : m.id} · Torznab {m.newznab}
						</p>
					</div>
				</div>
				<div class="flex items-center gap-3 text-sm">
					<span class="text-stone-500">Opens in</span>
					<span class="inscription text-xs text-ink-800">{viewerLabel(m.viewer)}</span>
					{#if ex}
						<a
							class="inscription border border-ink-800 px-3 py-1 text-[0.6rem] text-ink-800 hover:bg-ink-800 hover:text-gilt-300"
							href={resolve('/item/[identifier]', { identifier: ex.identifier })}
						>
							See an example
						</a>
					{/if}
				</div>
			</div>
			<p class="mt-3 max-w-3xl text-ink-700">{m.description}</p>
			<div class="mt-4 overflow-x-auto">
				<table class="w-full min-w-[44rem] table-fixed text-left text-sm">
					<thead>
						<tr class="inscription text-[0.6rem] text-stone-500">
							<th class="w-[24%] py-2 pr-4 font-normal">Format</th>
							<th class="w-[16%] py-2 pr-4 font-normal">Files</th>
							<th class="w-[16%] py-2 pr-4 font-normal">Viewer</th>
							<th class="w-[18%] py-2 pr-4 font-normal">How</th>
							<th class="py-2 font-normal">Notes</th>
						</tr>
					</thead>
					<tbody>
						{#each m.formats as f (f.format + f.extensions)}
							<tr class="border-t border-stone-300 align-top">
								<td class="py-2 pr-4 text-ink-900">{f.format}</td>
								<td class="py-2 pr-4 font-mono text-xs text-ink-500">{f.extensions}</td>
								<td class="py-2 pr-4">
									{viewerLabel(f.viewer)}
									{#if !viewerMocked(f.viewer)}<span class="text-xs text-stone-500 italic">
											(planned)
										</span>{/if}
								</td>
								<td class="py-2 pr-4 whitespace-nowrap text-ink-500">{via[f.via]}</td>
								<td class="py-2 text-ink-500 italic">{f.note ?? ''}</td>
							</tr>
						{/each}
					</tbody>
				</table>
			</div>
		</section>
	{/each}
</div>
