<!--
	An Ionic column in line art: a thin abacus, the canalis band that rolls
	down into a spiral volute on each side, egg-and-dart on the echinus, a
	bead astragal, a fluted shaft and an Attic base. The shaft stretches to
	fill the column's height, so a column can stand from the steps up to the
	entablature. Purely decorative.
-->
<script lang="ts">
	interface Props {
		/** Gilt lines on the dark nave, or stone on a light ground. */
		tone?: 'stone' | 'gilt';
		/** Number of flutes visible on the shaft. */
		flutes?: number;
		/** Sizing and placement; the column fills the height it is given. */
		class?: string;
	}

	let { tone = 'stone', flutes = 7, class: className = '' }: Props = $props();

	// Gilt is pure line art; stone gets a flat fill so it reads on a light page.
	const p = $derived(
		tone === 'gilt'
			? { line: '#c29c45', fine: '#e8d08a', fill: 'none' }
			: { line: '#94845f', fine: '#b9a985', fill: '#ece4d2' }
	);

	// Flute lines across the shaft (x 22..78).
	const fluteXs = $derived(
		Array.from({ length: flutes - 1 }, (_, i) => 22 + ((i + 1) * 56) / flutes)
	);

	/**
	 * A volute: a spiral that starts at the top of its circle and winds inward.
	 * `dir` -1 rolls out to the left, +1 to the right.
	 */
	function volute(cx: number, cy: number, r: number, dir: 1 | -1): string {
		const turns = 2.25;
		const steps = 140;
		const pts: string[] = [];
		for (let i = 0; i <= steps; i++) {
			const t = i / steps;
			const a = dir * t * turns * 2 * Math.PI;
			const radius = r * (1 - 0.8 * t);
			pts.push(
				`${(cx + radius * Math.sin(a)).toFixed(2)} ${(cy - radius * Math.cos(a)).toFixed(2)}`
			);
		}
		return `M${pts.join(' L')}`;
	}

	const VOLUTES = [
		{ cx: 15, dir: -1 as const },
		{ cx: 85, dir: 1 as const }
	];
	const VCY = 21;
	const VR = 13;
</script>

<div class={['flex flex-col', className]} aria-hidden="true">
	<!-- Capital -->
	<svg viewBox="0 0 100 40" class="block h-auto w-full shrink-0 overflow-visible" focusable="false">
		<g fill="none" stroke={p.line} stroke-width="0.9" stroke-linecap="round">
			<!-- Abacus, flush with the top so the column bears the entablature -->
			<rect x="4" y="0" width="92" height="7" fill={p.fill} />
			<!-- Canalis: the band that runs across and rolls into the volutes -->
			<path d="M{VOLUTES[0].cx} {VCY - VR} L{VOLUTES[1].cx} {VCY - VR}" />
			{#each VOLUTES as v (v.cx)}
				<circle cx={v.cx} cy={VCY} r={VR} fill={p.fill} />
				<path d={volute(v.cx, VCY, VR, v.dir)} />
				<circle cx={v.cx} cy={VCY} r="2" fill={p.line} stroke="none" />
			{/each}
			<!-- Echinus with egg-and-dart -->
			<path d="M27 8 Q50 30 73 8" fill={p.fill} />
			{#each [40, 50, 60] as x (x)}
				<ellipse cx={x} cy="12.5" rx="3" ry="3.2" stroke={p.fine} stroke-width="0.7" />
			{/each}
			{#each [45, 55] as x (x)}
				<path
					d="M{x} 8.5 L{x} 14.5 M{x - 1.4} 13 L{x} 15.5 L{x + 1.4} 13"
					stroke={p.fine}
					stroke-width="0.6"
				/>
			{/each}
			<!-- Astragal: a string of beads -->
			{#each [27, 33, 39, 45, 51, 57, 63, 69, 75] as x (x)}
				<circle cx={x - 2.5} cy="33" r="1.6" stroke-width="0.6" />
			{/each}
			<path d="M21 30.5 L79 30.5 M21 35.5 L79 35.5" stroke-width="0.6" />
			<!-- Neck down into the shaft -->
			<path d="M21 35.5 L21 40 M79 35.5 L79 40" />
		</g>
	</svg>

	<!-- Shaft: stretches vertically; strokes keep their width. -->
	<div class="relative min-h-0 flex-1">
		<svg
			viewBox="0 0 100 460"
			preserveAspectRatio="none"
			class="absolute inset-0 block size-full"
			focusable="false"
		>
			<path
				d="M21 0 Q19 230 22 460 L78 460 Q81 230 79 0 Z"
				fill={p.fill}
				stroke={p.line}
				stroke-width="0.9"
				vector-effect="non-scaling-stroke"
			/>
			{#each fluteXs as x (x)}
				<line
					x1={x}
					y1="6"
					x2={x}
					y2="454"
					stroke={p.line}
					stroke-width="0.7"
					opacity="0.6"
					vector-effect="non-scaling-stroke"
				/>
			{/each}
		</svg>
	</div>

	<!-- Attic base: torus, scotia, torus, plinth -->
	<svg viewBox="0 0 100 40" class="block h-auto w-full shrink-0" focusable="false">
		<g fill={p.fill} stroke={p.line} stroke-width="0.9">
			<rect x="17" y="0" width="66" height="6" rx="3" />
			<path d="M19 8 Q50 13 81 8" fill="none" stroke-width="0.6" />
			<rect x="12" y="14" width="76" height="9" rx="4.5" />
			<rect x="5" y="25" width="90" height="15" />
		</g>
	</svg>
</div>
