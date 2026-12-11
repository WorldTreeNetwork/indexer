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
	args={{ record, extras: { missing: false, restricted: false } }}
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

<!-- Confirmed withdrawn items retain the signed hash but offer no torrent. -->
<Story
	name="Missing"
	args={{ record, extras: { missing: true, restricted: false } }}
	play={async ({ canvas }) => {
		await expect(canvas.queryByRole('link', { name: 'Download .torrent' })).not.toBeInTheDocument();
		await expect(canvas.getByText(record.infohash, { exact: true })).toBeVisible();
	}}
/>
<!-- Browse availability is separate from borrowing availability. -->
<Story
	name="Restricted"
	args={{
		record,
		extras: {
			missing: false,
			restricted: true,
			availability: {
				available_to_browse: true,
				available_to_borrow: false,
				available_browsable_copies: 1,
				max_browsable_copies: 1,
				available_borrowable_copies: 0,
				max_borrowable_copies: 0
			}
		}
	}}
	play={async ({ canvas }) => {
		await expect(canvas.queryByRole('link', { name: 'Download .torrent' })).not.toBeInTheDocument();
		await expect(
			canvas.getByRole('link', { name: 'View at the Internet Archive' })
		).toHaveAttribute('href', `https://archive.org/details/${record.identifier}`);
	}}
/>
<!-- A restricted item can remain borrowable even when the availability service fails. -->
<Story
	name="Loan availability unavailable"
	args={{ record, extras: { missing: false, restricted: true, availability: null } }}
/>
<!-- Metadata failure must not claim withdrawal or offer an unchecked download. -->
<Story
	name="Metadata unavailable"
	args={{ record, extras: { missing: false, restricted: false, unavailable: true } }}
/>
<!-- Before metadata arrives the signed hash is already visible. -->
<Story name="Pending metadata" args={{ record }} />
