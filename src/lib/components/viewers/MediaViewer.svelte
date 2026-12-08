<!--
	Chooses the viewer for an item from its mediatype, and hands it the files
	it needs. The mapping lives in `MEDIATYPES`, so the media page and this
	component cannot disagree.
-->
<script lang="ts">
	import {
		fileUrl,
		itemPageUrl,
		pageUrl,
		thumbUrl,
		type ArchiveExtras
	} from '#lib/indexer/archive.ts';
	import { mediatypeInfo } from '#lib/indexer/mediatypes.ts';
	import type { IndexRecord, ItemDetail, ItemFile } from '#lib/indexer/types.ts';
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
		/** Members beyond `members`, for the shelf's "and N more". */
		membersTotal?: number;
		/**
		 * archive.org details for a real item. With them the viewers play the
		 * item's files from archive.org; without them (stories) they mock.
		 */
		extras?: ArchiveExtras;
	}

	let { detail, members = [], membersTotal, extras }: Props = $props();

	const live = $derived(extras !== undefined);
	const src = (f: ItemFile) => fileUrl(detail.identifier, f.name);
	const firstOf = (...formats: string[]) => {
		for (const fmt of formats) {
			const hit = detail.files.find((f) => f.format === fmt);
			if (hit) return hit;
		}
		return undefined;
	};
	const video = $derived(firstOf('h.264', 'h.264 IA', 'MPEG4', '512Kb MPEG4', 'WebM', 'Ogg Video'));
	const tracks = $derived.by(() => {
		for (const fmt of ['VBR MP3', '128Kbps MP3', '64Kbps MP3', 'MP3', 'Ogg Vorbis']) {
			const t = detail.files.filter((f) => f.format === fmt);
			if (t.length) return t;
		}
		return [];
	});
	const pages = $derived(extras?.pages);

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

{#snippet outside(why: string)}
	<div class="stone keyline flex flex-col items-center gap-4 px-6 py-14 text-center">
		<p class="max-w-md font-serif text-xl text-ink-800">{why}</p>
		<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- archive.org item page -->
		<a
			href={itemPageUrl(detail.identifier)}
			rel="external"
			class="inscription border border-ink-800 px-4 py-2 text-xs text-ink-800 hover:bg-ink-800 hover:text-gilt-300"
		>
			Open at the Internet Archive
		</a>
	</div>
{/snippet}

{#if live && extras?.missing}
	{@render outside('The Internet Archive has no item by this name now, or has withdrawn it.')}
{:else if live && extras?.restricted && viewer !== 'collection'}
	{@render outside(
		'This item is in the Internet Archive’s lending library. Borrow it there; its pages and files cannot be shown here.'
	)}
{:else if viewer === 'book'}
	{#if live && !pages}
		<FileTable identifier={detail.identifier} files={detail.files} />
	{:else if live && pages}
		<BookReader
			title={detail.title}
			creator={detail.creator}
			{pages}
			pageImages={Array.from({ length: pages }, (_, i) => pageUrl(detail.identifier, i))}
		/>
	{:else}
		<BookReader title={detail.title} creator={detail.creator} />
	{/if}
{:else if viewer === 'video'}
	{#if live && !video}
		<FileTable identifier={detail.identifier} files={detail.files} />
	{:else}
		<VideoPlayer
			title={detail.title}
			sources={byFormat('h.264', 'Ogg Video', 'WebM')}
			src={live && video ? src(video) : undefined}
			poster={live ? thumbUrl(detail.identifier) : undefined}
			hasCaptions={byFormat('SubRip').length > 0}
		/>
	{/if}
{:else if viewer === 'audio' || viewer === 'concert'}
	{#if live && tracks.length === 0}
		<FileTable identifier={detail.identifier} files={detail.files} />
	{:else}
		<AudioPlayer
			tracks={live ? tracks : byFormat('VBR MP3')}
			mode={viewer === 'concert' ? 'concert' : 'gramophone'}
			notes={viewer === 'concert' ? detail.description : undefined}
			srcFor={live ? src : undefined}
		/>
	{/if}
{:else if viewer === 'emulator'}
	{#if live}
		<!-- The Internet Archive's own emulator, in its embed -->
		<div class="nave keyline p-3">
			<iframe
				title="{detail.title}, in the Internet Archive's emulator"
				src="https://archive.org/embed/{encodeURIComponent(detail.identifier)}"
				class="aspect-[4/3] w-full bg-ink-950"
				allow="fullscreen; gamepad"
				loading="lazy"
			></iframe>
		</div>
	{:else if platform === 'Source'}
		<FileTable identifier={detail.identifier} files={detail.files} />
	{:else}
		<Emulator title={detail.title} {platform} />
	{/if}
{:else if viewer === 'gallery'}
	<Gallery
		title={detail.title}
		images={live ? byFormat('JPEG', 'PNG', 'GIF').slice(0, 60) : byFormat('JPEG')}
		srcFor={live ? src : undefined}
	/>
{:else if viewer === 'data'}
	<DataRoom files={detail.files} {live} />
{:else if viewer === 'web'}
	{#if live}
		{@render outside('Web crawls replay in the Wayback Machine; the files below are the WARCs.')}
	{:else}
		<WebCapture />
	{/if}
{:else if viewer === 'collection'}
	<Shelf
		members={members.slice(0, 12)}
		more={Math.max(0, (membersTotal ?? members.length) - Math.min(12, members.length))}
	/>
{:else}
	<FileTable identifier={detail.identifier} files={detail.files} />
{/if}
