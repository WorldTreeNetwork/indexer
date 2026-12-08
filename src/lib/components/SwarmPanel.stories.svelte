<script module lang="ts">
	import { expect } from 'storybook/test';
	import preview from '../../../.storybook/preview';
	import SwarmPanel from './SwarmPanel.svelte';
	import { getRecord } from '#lib/indexer/mock.ts';
	import { archiveTorrentUrl, magnetUri } from '#lib/indexer/format.ts';

	const { Story } = preview.meta({ component: SwarmPanel });
	const record = getRecord('gd1977-05-08.sbd.hicks')!;
</script>

<!-- The .torrent is the download. The magnet uses the Archive's trackers and webseed. -->
<Story
	name="Item"
	args={{ record }}
	play={async ({ canvas }) => {
		const torrent = canvas.getByRole('link', { name: 'Download .torrent' });
		await expect(torrent).toHaveAttribute('href', archiveTorrentUrl(record.identifier));
		const magnet = canvas.getByRole('link', { name: 'Open magnet link' });
		await expect(magnet).toHaveAttribute(
			'href',
			magnetUri(record.infohash, record.title, record.identifier)
		);
		await expect(canvas.getByText(/supports webseeds/)).toBeVisible();
		await expect(canvas.queryByText('Seeding')).not.toBeInTheDocument();
		await expect(canvas.queryByText(/worldtree/)).not.toBeInTheDocument();
	}}
>
	{#snippet template(args)}<div class="w-80"><SwarmPanel {...args} /></div>{/snippet}
</Story>
