<script module lang="ts">
	import preview from '../../../../.storybook/preview';
	import Shelf from './Shelf.svelte';
	import { RECORDS } from '#lib/indexer/mock.ts';

	const { Story } = preview.meta({ component: Shelf });
	const members = RECORDS.filter((r) => r.collections.includes('prelinger'));
</script>

<!-- A collection's members, with more beyond the shelf. -->
<Story name="With more" args={{ members: members.slice(0, 12), more: 4 }} />

<!-- A small collection, all shown. -->
<Story name="All shown" args={{ members: members.slice(0, 3) }} />

<!-- A collection whose members the index does not list. -->
<Story name="Empty" args={{ members: [] }} />
