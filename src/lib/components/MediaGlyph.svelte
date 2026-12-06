<!-- Line glyph for a mediatype, in the house's thin-stroke deco manner. -->
<script lang="ts">
	import type { Mediatype } from '#lib/indexer/types.ts';

	interface Props {
		mediatype: Mediatype;
		/** Accessible name; leave empty when a visible label sits next to it. */
		label?: string;
		class?: string;
	}

	let { mediatype, label = '', class: className = 'size-6' }: Props = $props();
</script>

<svg
	viewBox="0 0 32 32"
	class={className}
	fill="none"
	stroke="currentColor"
	stroke-width="1.4"
	stroke-linecap="round"
	stroke-linejoin="round"
	role={label ? 'img' : undefined}
	aria-label={label || undefined}
	aria-hidden={label ? undefined : 'true'}
>
	{#if mediatype === 'texts'}
		<path d="M16 8 C12 6 7 6 4 7 V25 C7 24 12 24 16 26 C20 24 25 24 28 25 V7 C25 6 20 6 16 8 Z" />
		<path d="M16 8 V26" />
		<path d="M7 11 H13 M7 14 H13 M7 17 H12 M19 11 H25 M19 14 H25 M19 17 H24" opacity="0.6" />
	{:else if mediatype === 'movies'}
		<rect x="4" y="8" width="18" height="16" rx="1" />
		<path d="M22 13 L28 9 V23 L22 19" />
		<path
			d="M4 12 H22 M4 20 H22 M8 8 V12 M13 8 V12 M18 8 V12 M8 20 V24 M13 20 V24 M18 20 V24"
			opacity="0.6"
		/>
	{:else if mediatype === 'audio'}
		<path d="M5 26 H15 M10 26 V20 M10 20 L14 16" />
		<path d="M14 16 L22 5 C25 7 28 11 28 15 Z" />
		<circle cx="10" cy="20" r="2" />
	{:else if mediatype === 'etree'}
		<path d="M11 5 C7 9 7 23 11 27 M21 5 C25 9 25 23 21 27" />
		<path d="M11 5 H21 M11 27 H21 M14 9 V23 M16 9 V23 M18 9 V23" opacity="0.7" />
		<path d="M13 9 H19" />
	{:else if mediatype === 'software'}
		<path d="M6 5 H23 L27 9 V27 H6 Z" />
		<rect x="10" y="5" width="11" height="7" />
		<rect x="10" y="17" width="13" height="10" />
		<path d="M18 7 V10" />
	{:else if mediatype === 'image'}
		<rect x="4" y="6" width="24" height="20" />
		<rect x="7" y="9" width="18" height="14" opacity="0.6" />
		<circle cx="20" cy="13" r="2" />
		<path d="M7 21 L13 15 L18 20 L21 17 L25 21" />
	{:else if mediatype === 'data'}
		<ellipse cx="16" cy="8" rx="10" ry="3" />
		<path d="M6 8 V24 C6 26 10.5 27 16 27 C21.5 27 26 26 26 24 V8" />
		<path
			d="M6 13.5 C6 15.5 10.5 16.5 16 16.5 C21.5 16.5 26 15.5 26 13.5 M6 19 C6 21 10.5 22 16 22 C21.5 22 26 21 26 19"
			opacity="0.6"
		/>
	{:else if mediatype === 'web'}
		<circle cx="16" cy="16" r="11" />
		<path d="M5 16 H27 M16 5 C12 9 12 23 16 27 C20 23 20 9 16 5" />
		<path d="M7 10 H25 M7 22 H25" opacity="0.6" />
	{:else if mediatype === 'collection'}
		<path d="M4 27 H28 M4 6 H28 L16 2 Z" />
		<path d="M7 9 V24 M12 9 V24 M20 9 V24 M25 9 V24" />
		<path d="M5 24 H27 M5 9 H27" opacity="0.6" />
	{:else}
		<path d="M16 4 L28 16 L16 28 L4 16 Z" />
		<path d="M16 10 L22 16 L16 22 L10 16 Z" opacity="0.6" />
	{/if}
</svg>
