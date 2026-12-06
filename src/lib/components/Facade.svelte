<!--
	The building front: a pediment with rays out of a tetractys, a carved
	entablature, and two columns framing whatever stands in the doorway.
	Columns drop away on narrow screens; the pediment stays.
-->
<script lang="ts">
	import type { Snippet } from 'svelte';
	import Column from './Column.svelte';

	interface Props {
		/** Words carved in the frieze. */
		inscription: string;
		/** Small line above the doorway content. */
		kicker?: string;
		children?: Snippet;
	}

	let { inscription, kicker, children }: Props = $props();

	const rays = Array.from({ length: 13 }, (_, i) => -72 + i * 12);

	// Rows of one, two, three and four points, inside the half-dome.
	const tetractys = [1, 2, 3, 4].flatMap((n, row) =>
		Array.from({ length: n }, (_, j) => [500 + (j - (n - 1) / 2) * 15, 100 + row * 13] as const)
	);
</script>

<section class="nave relative overflow-hidden">
	<div class="mx-auto max-w-6xl px-4 pt-10 sm:px-8">
		<!-- Pediment: gilt line art, the same hand as the columns -->
		<svg viewBox="0 0 1000 150" class="block w-full" aria-hidden="true" focusable="false">
			<g fill="none" stroke="#c29c45">
				<!-- raking cornice: two gables -->
				<path d="M0 150 L500 14 L1000 150" stroke-width="2" />
				<path d="M48 150 L500 40 L952 150" stroke-width="1" />
				<path d="M96 150 L500 58 L904 150" stroke-width="0.8" opacity="0.45" />
				<!-- rays out of the tetractys -->
				{#each rays as angle (angle)}
					<line
						x1="500"
						y1="150"
						x2={500 + Math.sin((angle * Math.PI) / 180) * 104}
						y2={150 - Math.cos((angle * Math.PI) / 180) * 104}
						stroke-width={angle === 0 ? 2 : 1}
						opacity={1 - Math.abs(angle) / 110}
					/>
				{/each}
				<path d="M440 150 A60 60 0 0 1 560 150 Z" fill="#10131f" stroke-width="1.5" />
			</g>
			<!-- The tetractys: one, two, three, four; ten in all -->
			{#each tetractys as [x, y] (`${x},${y}`)}
				<circle cx={x} cy={y} r="2.8" fill="#e8d08a" />
			{/each}
		</svg>

		<!-- Entablature: cornice ledge, frieze with the inscription, architrave with dentils -->
		<div class="h-2 border-y border-gilt-500/70"></div>
		<div class="keyline border-b border-gilt-600/60 py-3 text-center">
			<p class="inscription text-lg text-gilt-300 sm:text-2xl md:text-3xl">{inscription}</p>
		</div>
		<div
			class="h-3 border-b border-gilt-600/70 bg-[repeating-linear-gradient(90deg,rgb(194_156_69/0.45)_0_8px,transparent_8px_20px)]"
			aria-hidden="true"
		></div>
		<div class="h-1.5 border-b border-gilt-600/70" aria-hidden="true"></div>
	</div>

	<!-- Portico: the columns run from the architrave down to the steps -->
	<div
		class="mx-auto grid max-w-6xl grid-cols-1 items-stretch gap-6 px-4 sm:px-8 md:grid-cols-[110px_1fr_110px] lg:grid-cols-[150px_1fr_150px]"
	>
		<div class="hidden md:block"><Column tone="gilt" class="h-full min-h-[440px] w-full" /></div>
		<div class="flex min-w-0 flex-col items-center justify-center gap-6 py-12 text-center md:py-20">
			{#if kicker}
				<p class="inscription text-xs text-gilt-400">{kicker}</p>
			{/if}
			{@render children?.()}
		</div>
		<div class="hidden md:block"><Column tone="gilt" class="h-full min-h-[440px] w-full" /></div>
	</div>

	<!-- Steps -->
	<div class="mx-auto max-w-6xl px-4 sm:px-8" aria-hidden="true">
		<div class="h-3 border-t border-gilt-500/70 bg-gilt-700/40"></div>
		<div class="mx-[-1rem] h-3 border-t border-gilt-600/50 bg-gilt-700/25 sm:mx-[-2rem]"></div>
	</div>
	<div class="h-3 border-t border-gilt-600/40 bg-gilt-700/15" aria-hidden="true"></div>
</section>
