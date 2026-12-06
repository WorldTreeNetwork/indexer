<!--
	A web crawl: the captured URLs from its CDX index, a frame for the chosen
	capture, and replay at the Wayback Machine.
-->
<script lang="ts">
	interface Capture {
		url: string;
		/** 14-digit Wayback timestamp. */
		timestamp: string;
		mime: string;
		status: number;
	}

	interface Props {
		/** Captures from the CDX index; the mockup invents some. */
		captures?: Capture[];
	}

	const invented: Capture[] = [
		['http://www.geocities.com/Area51/Nebula/4211/', '20091026083012', 'text/html', 200],
		[
			'http://www.geocities.com/Heartland/Prairie/2187/index.html',
			'20091026091544',
			'text/html',
			200
		],
		[
			'http://www.geocities.com/SunsetStrip/Club/9006/guestbook.htm',
			'20091026101203',
			'text/html',
			200
		],
		[
			'http://www.geocities.com/Athens/Acropolis/1342/myths.html',
			'20091026113309',
			'text/html',
			200
		],
		[
			'http://www.geocities.com/TimesSquare/Arcade/7720/under_construction.gif',
			'20091026120058',
			'image/gif',
			200
		],
		['http://www.geocities.com/Tokyo/Garden/3012/', '20091026131722', 'text/html', 301]
	].map(([url, timestamp, mime, status]) => ({ url, timestamp, mime, status }) as Capture);

	let { captures = invented }: Props = $props();

	let chosen = $state(0);
	let filter = $state('');

	const shown = $derived(
		captures.filter((c) => c.url.toLowerCase().includes(filter.toLowerCase()))
	);
	const capture = $derived(shown[chosen] ?? shown[0]);
	const when = (ts: string) =>
		`${ts.slice(0, 4)}-${ts.slice(4, 6)}-${ts.slice(6, 8)} ${ts.slice(8, 10)}:${ts.slice(10, 12)}`;
	const wayback = (c: Capture) => `https://web.archive.org/web/${c.timestamp}/${c.url}`;
</script>

<div class="grid gap-4 md:grid-cols-[20rem_1fr]" role="region" aria-label="Web capture browser">
	<div class="flex flex-col border border-stone-300 bg-stone-50">
		<label class="border-b border-stone-300 p-2">
			<span class="sr-only">Filter captured URLs</span>
			<input
				type="search"
				bind:value={filter}
				oninput={() => (chosen = 0)}
				placeholder="Filter URLs"
				class="w-full border-stone-300 bg-white px-2 py-1 font-mono text-xs focus:border-gilt-600 focus:ring-0"
			/>
		</label>
		<ul class="max-h-80 overflow-y-auto">
			{#each shown as c, i (c.url + c.timestamp)}
				<li>
					<button
						type="button"
						onclick={() => (chosen = i)}
						aria-current={c === capture ? 'true' : undefined}
						class="w-full border-b border-stone-200 px-3 py-2 text-left hover:bg-stone-200/60 aria-[current=true]:bg-ink-900 aria-[current=true]:text-gilt-300"
					>
						<span class="block truncate font-mono text-[0.7rem]">
							{c.url.replace(/^https?:\/\//, '')}
						</span>
						<span class="block text-[0.65rem] opacity-70">
							{when(c.timestamp)} · {c.mime} · {c.status}
						</span>
					</button>
				</li>
			{:else}
				<li class="p-3 text-sm text-stone-500 italic">No captured URL matches.</li>
			{/each}
		</ul>
	</div>

	{#if capture}
		<div class="flex min-w-0 flex-col border border-stone-400 bg-white shadow-md">
			<div class="flex items-center gap-2 border-b border-stone-300 bg-stone-200 px-3 py-2">
				<span class="flex gap-1" aria-hidden="true">
					<span class="size-2.5 rounded-full bg-stone-400"></span><span
						class="size-2.5 rounded-full bg-stone-400"
					></span><span class="size-2.5 rounded-full bg-stone-400"></span>
				</span>
				<span class="flex-1 truncate bg-white px-2 py-0.5 font-mono text-[0.7rem] text-ink-700">
					{capture.url}
				</span>
			</div>
			<div
				class="flex aspect-[16/10] flex-col items-center justify-center gap-3 bg-[repeating-linear-gradient(45deg,#f5f0e4_0_10px,#fbf8f1_10px_20px)] p-6 text-center"
			>
				<p class="inscription text-[0.6rem] text-stone-500">Captured {when(capture.timestamp)}</p>
				<p class="font-serif text-lg text-ink-800">Replay runs at the Wayback Machine</p>
				<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- external Wayback URL -->
				<a
					href={wayback(capture)}
					rel="external"
					class="inscription border border-ink-800 px-4 py-2 text-xs text-ink-800 hover:bg-ink-800 hover:text-gilt-300"
				>
					Open this capture
				</a>
			</div>
		</div>
	{/if}
</div>
