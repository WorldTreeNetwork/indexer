<script lang="ts">
	import ItemRecordPage from '#lib/components/ItemRecordPage.svelte';
	import type { PageProps } from './$types';
	let { data }: PageProps = $props();
</script>

{#key data.record.identifier}
	<ItemRecordPage record={data.record} enrichment={data.enrichment} />
{/key}
