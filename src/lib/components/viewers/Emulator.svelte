<!--
	Boots a program in the page. Wired up, this mounts an emulator core
	(DOSBox, an Amiga or console core) over the item's ZIP or disk image.
	The mockup plays the boot sequence on a phosphor screen.
-->
<script lang="ts">
	interface Props {
		title: string;
		/** Which machine the program runs on, e.g. "MS-DOS", "Amiga 500". */
		platform: string;
	}

	let { title, platform }: Props = $props();

	let phase = $state<'idle' | 'booting' | 'running'>('idle');
	let lines = $state<string[]>([]);
	let fullscreen = $state(false);

	const bootScript = $derived([
		`${platform} emulator, running in WebAssembly`,
		'Memory test ... 640K OK',
		`Mounting ${title}`,
		'Loading...',
		''
	]);

	function boot() {
		phase = 'booting';
		lines = [];
		bootScript.forEach((line, i) => {
			setTimeout(
				() => {
					lines = [...lines, line];
					if (i === bootScript.length - 1) phase = 'running';
				},
				450 * (i + 1)
			);
		});
	}
</script>

<div class="flex flex-col gap-3" role="region" aria-label="Emulator">
	<div
		class={[
			'mx-auto w-full rounded-lg bg-[#2b2620] p-4 shadow-[0_30px_60px_-30px_rgb(0_0_0/0.8)] sm:p-6',
			fullscreen ? 'max-w-none' : 'max-w-3xl'
		]}
	>
		<div
			class="relative aspect-[4/3] overflow-hidden rounded-[1.5rem/1rem] bg-[#06130c] shadow-[inset_0_0_60px_rgb(0_0_0/0.9)]"
		>
			<div
				class="absolute inset-0 opacity-25"
				style="background-image: repeating-linear-gradient(0deg, #000 0 1px, transparent 1px 3px)"
				aria-hidden="true"
			></div>
			{#if phase === 'idle'}
				<div class="flex h-full flex-col items-center justify-center gap-5 p-6 text-center">
					<p class="font-mono text-sm text-[#7cf5a5]">{platform}</p>
					<p class="font-mono text-lg text-[#c8ffd9] sm:text-xl">{title}</p>
					<button
						type="button"
						onclick={boot}
						class="border border-[#7cf5a5] px-5 py-2 font-mono text-sm text-[#7cf5a5] hover:bg-[#7cf5a5] hover:text-[#06130c]"
					>
						▶ Power on
					</button>
					<p class="max-w-sm font-mono text-[0.7rem] text-[#7cf5a5]/70">
						Runs in this tab. Nothing is installed.
					</p>
				</div>
			{:else}
				<div class="h-full p-5 font-mono text-sm leading-relaxed text-[#7cf5a5]" aria-live="polite">
					{#each lines as line, i (i)}
						<p>{line}</p>
					{/each}
					{#if phase === 'running'}
						<p class="mt-6 text-center text-lg text-[#c8ffd9]">{title}</p>
						<p class="mt-2 text-center">
							Press any key to begin<span class="animate-pulse">_</span>
						</p>
					{:else}
						<span class="animate-pulse">_</span>
					{/if}
				</div>
			{/if}
		</div>
		<div class="mt-3 flex items-center justify-between">
			<span class="inscription text-[0.55rem] text-stone-400">{platform}</span>
			<span
				class={[
					'size-2 rounded-full',
					phase === 'idle' ? 'bg-stone-600' : 'bg-[#7cf5a5] shadow-[0_0_8px_#7cf5a5]'
				]}
				aria-hidden="true"
			></span>
		</div>
	</div>
	<div class="flex justify-center gap-2">
		<button
			type="button"
			class="viewer-btn"
			onclick={() => {
				phase = 'idle';
				lines = [];
			}}
			disabled={phase === 'idle'}
		>
			Reset
		</button>
		<button
			type="button"
			class="viewer-btn"
			aria-pressed={fullscreen}
			onclick={() => (fullscreen = !fullscreen)}
		>
			Wide
		</button>
	</div>
</div>
