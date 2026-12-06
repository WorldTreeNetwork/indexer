<!--
	Chooses the viewer for an item from its mediatype, and hands it the files
	it needs. The mapping lives in `MEDIATYPES`, so the media page and this
	component cannot disagree.
-->
<script lang="ts">
	import { mediatypeInfo } from '#lib/indexer/mediatypes.ts';
	import type { IndexRecord, ItemDetail } from '#lib/indexer/types.ts';
	import FileTable from '../FileTable.svelte';
	import AudioPlayer from './AudioPlayer.svelte';
	import BookReader from './BookReader.svelte';
	import DataRoom from './DataRoom.svelte';
	import Emulator from './Emulator.svelte';
	import Gallery from './Gallery.svelte';
	import Shelf from './Shelf.svelte';
	import VideoPlayer from './VideoPlayer.svelte';
	import WebCapture from './WebCapture.svelte';

	interface Props {
		detail: ItemDetail;
		/** Records of a collection's members. */
		members?: IndexRecord[];
	}

	let { detail, members = [] }: Props = $props();

	const viewer = $derived(mediatypeInfo(detail.mediatype).viewer);
	const byFormat = (...formats: string[]) => detail.files.filter((f) => formats.includes(f.format));

	const platform = $derived(
		detail.identifier.startsWith('amiga_')
			? 'Amiga 500'
			: detail.identifier.startsWith('win3_')
				? 'Windows 3.1'
				: detail.identifier.startsWith('msdos_')
					? 'MS-DOS'
					: 'Source'
	);
</script>

{#if viewer === 'book'}
	<BookReader title={detail.title} creator={detail.creator} />
{:else if viewer === 'video'}
	<VideoPlayer
		title={detail.title}
		sources={byFormat('h.264', 'Ogg Video', 'WebM')}
		hasCaptions={byFormat('SubRip').length > 0}
	/>
{:else if viewer === 'audio'}
	<AudioPlayer tracks={byFormat('VBR MP3')} />
{:else if viewer === 'concert'}
	<AudioPlayer tracks={byFormat('VBR MP3')} mode="concert" notes={detail.description} />
{:else if viewer === 'emulator'}
	{#if platform === 'Source'}
		<FileTable identifier={detail.identifier} files={detail.files} />
	{:else}
		<Emulator title={detail.title} {platform} />
	{/if}
{:else if viewer === 'gallery'}
	<Gallery title={detail.title} images={byFormat('JPEG')} />
{:else if viewer === 'data'}
	<DataRoom files={detail.files} />
{:else if viewer === 'web'}
	<WebCapture />
{:else if viewer === 'collection'}
	<Shelf members={members.slice(0, 12)} more={Math.max(0, members.length - 12)} />
{:else}
	<FileTable identifier={detail.identifier} files={detail.files} />
{/if}
