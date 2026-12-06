<!-- The masthead: monogram, the house name, the rooms, and whether this tab is sharing. -->
<script lang="ts">
	import { resolve } from '$app/paths';
	import type { MeshStatus } from '#lib/indexer/types.ts';

	interface Props {
		/** Path of the current page, to mark the active room. */
		current?: string;
		mesh?: MeshStatus['state'];
	}

	let { current = '/', mesh = 'off' }: Props = $props();

	const rooms = [
		{ href: resolve('/search'), path: '/search', label: 'Catalogue' },
		{ href: resolve('/media'), path: '/media', label: 'Media' },
		{ href: resolve('/ledger'), path: '/ledger', label: 'Register' }
	];
</script>

<header class="nave border-b border-gilt-600/50">
	<div
		class="mx-auto flex max-w-6xl flex-wrap items-center justify-between gap-x-6 gap-y-2 px-4 py-3 sm:px-8"
	>
		<a href={resolve('/')} class="flex items-center gap-3 text-gilt-300">
			<svg viewBox="0 0 40 40" class="size-9" aria-hidden="true" focusable="false">
				<path d="M20 3 L37 12 H3 Z" fill="none" stroke="currentColor" stroke-width="1.5" />
				<path
					d="M8 15 V32 M14 15 V32 M20 15 V32 M26 15 V32 M32 15 V32"
					stroke="currentColor"
					stroke-width="1.5"
				/>
				<path d="M4 34 H36 M2 37 H38" stroke="currentColor" stroke-width="1.5" />
			</svg>
			<span class="leading-none">
				<span class="inscription block text-base text-stone-50">WorldTree</span>
				<span class="inscription block text-[0.55rem] text-gilt-400">Open Stacks</span>
			</span>
		</a>

		<nav aria-label="Rooms">
			<ul class="flex items-center gap-1 sm:gap-4">
				{#each rooms as room (room.path)}
					<li>
						<a
							href={room.href}
							aria-current={current.startsWith(room.path) ? 'page' : undefined}
							class="inscription border-b border-transparent px-2 py-1 text-xs text-stone-200 hover:text-gilt-300 aria-[current=page]:border-gilt-400 aria-[current=page]:text-gilt-300"
						>
							{room.label}
						</a>
					</li>
				{/each}
				<li>
					<a
						href={resolve('/ledger#mesh')}
						class="flex items-center gap-2 px-2 py-1 text-xs text-stone-300 hover:text-gilt-300"
						title={mesh === 'joined'
							? 'This tab is sharing the catalogue'
							: 'This tab is not sharing'}
					>
						<span
							class={[
								'size-2 rounded-full',
								mesh === 'joined'
									? 'bg-verdigris-600'
									: mesh === 'connecting'
										? 'animate-pulse bg-gilt-400'
										: 'border border-stone-400'
							]}
							aria-hidden="true"
						></span>
						<span class="sr-only sm:not-sr-only">{mesh === 'joined' ? 'Sharing' : 'Mesh'}</span>
					</a>
				</li>
			</ul>
		</nav>
	</div>
</header>
