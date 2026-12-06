<script lang="ts">
	import './layout.css';
	import favicon from '#lib/assets/favicon.svg';
	import { page } from '$app/state';
	import SiteFooter from '#lib/components/SiteFooter.svelte';
	import SiteHeader from '#lib/components/SiteHeader.svelte';
	import { provideMesh } from '#lib/indexer/context.ts';
	import type { LayoutProps } from './$types';

	let { children }: LayoutProps = $props();

	const mesh = provideMesh();
</script>

<svelte:head>
	<link rel="icon" href={favicon} />
	<meta name="theme-color" content="#10131f" />
</svelte:head>

<a
	href="#main"
	class="sr-only focus:not-sr-only focus:absolute focus:top-2 focus:left-2 focus:z-50 focus:bg-gilt-300 focus:px-3 focus:py-2"
>
	Skip to content
</a>
<SiteHeader current={page.url.pathname} mesh={mesh.status.state} />
<main id="main">
	{@render children()}
</main>
<SiteFooter />
