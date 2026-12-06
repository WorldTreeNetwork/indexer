<script module lang="ts">
	import preview from '../../../.storybook/preview';
	import ResultRow from './ResultRow.svelte';
	import { getRecord, TRACKERS } from '#lib/indexer/mock.ts';

	const { Story } = preview.meta({ component: ResultRow });
	const episode = getRecord('otr_the_shadow_e001')!;
	const unclassified = getRecord('misc_upload_8f2a')!;
	const film = getRecord('nosferatu_1922')!;
</script>

<!-- A result in a list, with its ordinal and trackers on the magnet. -->
<Story name="Audio episode" args={{ record: episode, ordinal: 2, trackers: TRACKERS }} />

<!-- A film. -->
<Story name="Film" args={{ record: film, ordinal: 1, trackers: TRACKERS }} />

<!-- An item with no mediatype and no collections. -->
<Story name="Unclassified" args={{ record: { ...unclassified, collections: [] } }} />
