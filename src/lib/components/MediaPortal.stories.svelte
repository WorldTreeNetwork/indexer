<script module lang="ts">
	import preview from '../../../.storybook/preview';
	import MediaPortal from './MediaPortal.svelte';
	import { mediatypeInfo } from '#lib/indexer/mediatypes.ts';

	const { Story } = preview.meta({ component: MediaPortal });
</script>

<!-- A doorway that browses its hall. -->
<Story name="Browse texts" args={{ info: mediatypeInfo('texts'), to: 'browse' }}>
	{#snippet template(args)}<div class="w-56"><MediaPortal {...args} /></div>{/snippet}
</Story>

<!-- A doorway to the hall's formats on the media page. -->
<Story name="Coverage live music" args={{ info: mediatypeInfo('etree'), to: 'coverage' }}>
	{#snippet template(args)}<div class="w-56"><MediaPortal {...args} /></div>{/snippet}
</Story>
