<script module lang="ts">
	import preview from '../../../.storybook/preview';
	import SwarmPanel from './SwarmPanel.svelte';
	import { getRecord, getSwarm, TRACKERS } from '#lib/indexer/mock.ts';

	const { Story } = preview.meta({ component: SwarmPanel });
	const record = getRecord('gd1977-05-08.sbd.hicks')!;
</script>

<!-- A well-seeded item. -->
<Story name="Seeded" args={{ record, swarm: getSwarm(record.infohash), trackers: TRACKERS }}>
	{#snippet template(args)}<div class="w-80"><SwarmPanel {...args} /></div>{/snippet}
</Story>

<!-- No peers at all: the archive.org webseed is the only source. -->
<Story
	name="Webseed only"
	args={{ record, swarm: { seeders: 0, leechers: 0, completed: 0 }, trackers: TRACKERS }}
>
	{#snippet template(args)}<div class="w-80"><SwarmPanel {...args} /></div>{/snippet}
</Story>
