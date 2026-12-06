import type { Mediatype } from './types.ts';

/** Which in-page viewer renders a format. */
export type ViewerKind =
	| 'book'
	| 'pdf'
	| 'epub'
	| 'text'
	| 'video'
	| 'audio'
	| 'concert'
	| 'emulator'
	| 'gallery'
	| 'data'
	| 'web'
	| 'collection'
	| 'files';

export interface FormatSupport {
	/** archive.org's format name, as it appears in an item's file list. */
	format: string;
	extensions: string;
	viewer: ViewerKind;
	/** How the browser shows it: natively, through a library, or download only. */
	via: 'native' | 'library' | 'download';
	note?: string;
}

export interface MediatypeInfo {
	id: Mediatype;
	/** URL segment; `''` has no natural one. */
	slug: string;
	label: string;
	/** A line under the label on the portals. */
	motto: string;
	description: string;
	/** Torznab/Newznab category the server maps this mediatype to. */
	newznab: string;
	/** The viewer an item of this type opens in. */
	viewer: ViewerKind;
	formats: FormatSupport[];
}

/**
 * Every mediatype the index can hold, with every format we have to show.
 * This list is the coverage contract: the media page renders it, and a test
 * checks that each viewer named here exists.
 */
export const MEDIATYPES: MediatypeInfo[] = [
	{
		id: 'texts',
		slug: 'texts',
		label: 'Texts',
		motto: 'Books, periodicals, manuscripts',
		description:
			'Scanned books and documents. Most items carry page images plus OCR text, a PDF and often an EPUB.',
		newznab: '7000 Books',
		viewer: 'book',
		formats: [
			{
				format: 'Single Page Processed JP2 ZIP',
				extensions: '_jp2.zip',
				viewer: 'book',
				via: 'library',
				note: 'Two-page spread reader over page images'
			},
			{
				format: 'Text PDF',
				extensions: '.pdf',
				viewer: 'pdf',
				via: 'library',
				note: 'pdf.js, searchable'
			},
			{
				format: 'EPUB',
				extensions: '.epub',
				viewer: 'epub',
				via: 'library',
				note: 'Reflowable reader'
			},
			{
				format: 'DjVuTXT',
				extensions: '_djvu.txt',
				viewer: 'text',
				via: 'native',
				note: 'Full OCR text'
			},
			{ format: 'DjVu', extensions: '.djvu', viewer: 'files', via: 'download' },
			{ format: 'Kindle', extensions: '.mobi', viewer: 'files', via: 'download' },
			{ format: 'Plain Text', extensions: '.txt', viewer: 'text', via: 'native' },
			{
				format: 'Abbyy GZ',
				extensions: '_abbyy.gz',
				viewer: 'files',
				via: 'download',
				note: 'OCR layout data'
			}
		]
	},
	{
		id: 'movies',
		slug: 'movies',
		label: 'Moving Image',
		motto: 'Films, broadcasts, home movies',
		description:
			'Feature films, newsreels, educational and industrial films, television and amateur video. Derivatives in H.264 play in every browser.',
		newznab: '2000 Movies (5000 TV for television collections)',
		viewer: 'video',
		formats: [
			{ format: 'h.264', extensions: '.mp4', viewer: 'video', via: 'native' },
			{ format: 'h.264 IA', extensions: '.ia.mp4', viewer: 'video', via: 'native' },
			{ format: 'WebM', extensions: '.webm', viewer: 'video', via: 'native' },
			{
				format: 'Ogg Video',
				extensions: '.ogv',
				viewer: 'video',
				via: 'native',
				note: 'Firefox and Chromium'
			},
			{
				format: 'Matroska',
				extensions: '.mkv',
				viewer: 'video',
				via: 'native',
				note: 'Chromium when the codecs are H.264/VP9/AV1'
			},
			{ format: 'MPEG2', extensions: '.mpeg', viewer: 'files', via: 'download' },
			{ format: 'Cinepack / AVI', extensions: '.avi', viewer: 'files', via: 'download' },
			{
				format: 'QuickTime',
				extensions: '.mov',
				viewer: 'video',
				via: 'native',
				note: 'Safari; others when H.264'
			},
			{
				format: 'SubRip / WebVTT',
				extensions: '.srt .vtt',
				viewer: 'video',
				via: 'native',
				note: 'Caption tracks'
			},
			{
				format: 'Thumbnail',
				extensions: '.thumbs/*.jpg',
				viewer: 'video',
				via: 'native',
				note: 'Scrubber previews'
			}
		]
	},
	{
		id: 'audio',
		slug: 'audio',
		label: 'Audio',
		motto: 'Recordings, radio, the spoken word',
		description:
			'Music, old-time radio, audiobooks, podcasts and field recordings. Most items have a VBR MP3 and an Ogg derivative of each track.',
		newznab: '3000 Audio',
		viewer: 'audio',
		formats: [
			{ format: 'VBR MP3', extensions: '.mp3', viewer: 'audio', via: 'native' },
			{ format: 'Ogg Vorbis', extensions: '.ogg', viewer: 'audio', via: 'native' },
			{ format: 'Flac', extensions: '.flac', viewer: 'audio', via: 'native' },
			{ format: 'WAVE', extensions: '.wav', viewer: 'audio', via: 'native' },
			{ format: 'AAC / M4A', extensions: '.m4a', viewer: 'audio', via: 'native' },
			{ format: 'Opus', extensions: '.opus', viewer: 'audio', via: 'native' },
			{
				format: 'MIDI',
				extensions: '.mid',
				viewer: 'audio',
				via: 'library',
				note: 'Software synth'
			},
			{
				format: 'Spectrogram',
				extensions: '.png',
				viewer: 'audio',
				via: 'native',
				note: 'Shown under the waveform'
			},
			{
				format: 'Cue / M3U',
				extensions: '.cue .m3u',
				viewer: 'audio',
				via: 'native',
				note: 'Track list'
			}
		]
	},
	{
		id: 'etree',
		slug: 'etree',
		label: 'Live Music',
		motto: 'The Live Music Archive',
		description:
			'Concert recordings by trade-friendly artists, lossless from the taper, with the setlist and the recording lineage.',
		newznab: '3000 Audio',
		viewer: 'concert',
		formats: [
			{ format: 'Flac', extensions: '.flac', viewer: 'concert', via: 'native' },
			{ format: '24bit Flac', extensions: '.flac', viewer: 'concert', via: 'native' },
			{
				format: 'Shorten',
				extensions: '.shn',
				viewer: 'files',
				via: 'download',
				note: 'Played through its MP3 derivative'
			},
			{ format: 'VBR MP3', extensions: '.mp3', viewer: 'concert', via: 'native' },
			{ format: 'Ogg Vorbis', extensions: '.ogg', viewer: 'concert', via: 'native' },
			{
				format: 'Text',
				extensions: '.txt',
				viewer: 'concert',
				via: 'native',
				note: 'Setlist, lineage, taper notes'
			},
			{ format: 'Checksums', extensions: '.md5 .ffp .st5', viewer: 'files', via: 'download' }
		]
	},
	{
		id: 'software',
		slug: 'software',
		label: 'Software',
		motto: 'Programs, games, disk images',
		description:
			'DOS, Windows 3.x, classic home computers and consoles. Many items boot in the browser through an emulator.',
		newznab: '4000 PC',
		viewer: 'emulator',
		formats: [
			{
				format: 'ZIP (DOS)',
				extensions: '.zip',
				viewer: 'emulator',
				via: 'library',
				note: 'DOSBox in WebAssembly'
			},
			{
				format: 'ISO Image',
				extensions: '.iso .bin/.cue',
				viewer: 'emulator',
				via: 'library',
				note: 'Windows 3.x / 9x where supported'
			},
			{
				format: 'Disk image',
				extensions: '.adf .d64 .dsk .img .st',
				viewer: 'emulator',
				via: 'library',
				note: 'Amiga, C64, Apple II, Atari ST'
			},
			{
				format: 'Console ROM',
				extensions: '.nes .sfc .gb .gba .md .a26',
				viewer: 'emulator',
				via: 'library',
				note: 'Per-system cores'
			},
			{ format: 'Arcade (MAME)', extensions: '.zip', viewer: 'emulator', via: 'library' },
			{ format: 'Installer / EXE', extensions: '.exe .msi .dmg', viewer: 'files', via: 'download' },
			{ format: 'Source archive', extensions: '.tar.gz .7z', viewer: 'files', via: 'download' }
		]
	},
	{
		id: 'image',
		slug: 'image',
		label: 'Images',
		motto: 'Photographs, maps, prints',
		description:
			'Photographs, scanned art, maps and posters. Large originals are viewed tiled and zoomable.',
		newznab: '8000 Other',
		viewer: 'gallery',
		formats: [
			{ format: 'JPEG', extensions: '.jpg', viewer: 'gallery', via: 'native' },
			{ format: 'PNG', extensions: '.png', viewer: 'gallery', via: 'native' },
			{ format: 'GIF', extensions: '.gif', viewer: 'gallery', via: 'native' },
			{ format: 'WebP / AVIF', extensions: '.webp .avif', viewer: 'gallery', via: 'native' },
			{
				format: 'SVG',
				extensions: '.svg',
				viewer: 'gallery',
				via: 'native',
				note: 'Shown sandboxed as an image'
			},
			{
				format: 'TIFF',
				extensions: '.tif',
				viewer: 'gallery',
				via: 'library',
				note: 'Decoded in the browser'
			},
			{
				format: 'JPEG 2000',
				extensions: '.jp2',
				viewer: 'gallery',
				via: 'library',
				note: 'Deep zoom tiles'
			},
			{ format: 'Camera RAW', extensions: '.cr2 .nef .dng', viewer: 'files', via: 'download' }
		]
	},
	{
		id: 'data',
		slug: 'data',
		label: 'Data',
		motto: 'Datasets, dumps, scientific records',
		description:
			'Tabular and structured data, database dumps and research datasets. Small text formats preview in the page.',
		newznab: '8000 Other',
		viewer: 'data',
		formats: [
			{
				format: 'CSV / TSV',
				extensions: '.csv .tsv',
				viewer: 'data',
				via: 'native',
				note: 'Table preview'
			},
			{
				format: 'JSON / JSONL',
				extensions: '.json .jsonl',
				viewer: 'data',
				via: 'native',
				note: 'Tree preview'
			},
			{ format: 'XML', extensions: '.xml', viewer: 'data', via: 'native' },
			{
				format: 'Parquet',
				extensions: '.parquet',
				viewer: 'data',
				via: 'library',
				note: 'Schema and first rows'
			},
			{
				format: 'SQLite',
				extensions: '.sqlite .db',
				viewer: 'data',
				via: 'library',
				note: 'Tables and first rows'
			},
			{
				format: 'Archive',
				extensions: '.zip .tar .gz .7z',
				viewer: 'files',
				via: 'download',
				note: 'Member list only'
			}
		]
	},
	{
		id: 'web',
		slug: 'web',
		label: 'Web Crawls',
		motto: 'Captured websites',
		description:
			'WARC files from web crawls. The page lists the captured URLs; replay opens in the Wayback Machine.',
		newznab: '8000 Other',
		viewer: 'web',
		formats: [
			{
				format: 'WARC',
				extensions: '.warc.gz',
				viewer: 'web',
				via: 'library',
				note: 'Capture index and record preview'
			},
			{
				format: 'CDX Index',
				extensions: '.cdx.gz',
				viewer: 'web',
				via: 'native',
				note: 'URL list'
			},
			{ format: 'ARC', extensions: '.arc.gz', viewer: 'files', via: 'download' }
		]
	},
	{
		id: 'collection',
		slug: 'collection',
		label: 'Collections',
		motto: 'The shelves themselves',
		description:
			'A collection is an item that groups other items. It has members rather than media files.',
		newznab: '8000 Other',
		viewer: 'collection',
		formats: [
			{
				format: 'Members',
				extensions: '—',
				viewer: 'collection',
				via: 'native',
				note: 'Grid of member items'
			}
		]
	},
	{
		id: '',
		slug: 'unclassified',
		label: 'Unclassified',
		motto: 'Items without a mediatype',
		description:
			'The index allows an empty mediatype. These items open with their file list and the viewer of each file’s format.',
		newznab: '8000 Other',
		viewer: 'files',
		formats: [
			{
				format: 'Any',
				extensions: '*',
				viewer: 'files',
				via: 'download',
				note: 'Per-file viewer by format'
			}
		]
	}
];

export function mediatypeInfo(id: Mediatype): MediatypeInfo {
	return MEDIATYPES.find((m) => m.id === id) ?? MEDIATYPES[MEDIATYPES.length - 1];
}

export function mediatypeBySlug(slug: string): MediatypeInfo | undefined {
	return MEDIATYPES.find((m) => m.slug === slug);
}

/** Viewer kinds, in the order the media page lists them. */
/** `mocked`: the mockup has this viewer; otherwise it is planned and the format downloads. */
export const VIEWERS: { kind: ViewerKind; label: string; summary: string; mocked: boolean }[] = [
	{
		kind: 'book',
		label: 'Book reader',
		summary: 'Two-page spreads over page images, with page turn, zoom and OCR search.',
		mocked: true
	},
	{ kind: 'pdf', label: 'PDF', summary: 'Rendered in the page with pdf.js.', mocked: false },
	{ kind: 'epub', label: 'EPUB', summary: 'Reflowable text with chapters.', mocked: false },
	{ kind: 'text', label: 'Text', summary: 'Plain text and OCR output.', mocked: false },
	{
		kind: 'video',
		label: 'Cinema',
		summary: 'Video with caption tracks, derivatives and thumbnails.',
		mocked: true
	},
	{
		kind: 'audio',
		label: 'Gramophone',
		summary: 'Playlist of tracks with waveform and spectrogram.',
		mocked: true
	},
	{
		kind: 'concert',
		label: 'Concert hall',
		summary: 'Setlist, sets and encores, with lineage and taper notes.',
		mocked: true
	},
	{
		kind: 'emulator',
		label: 'Emulator',
		summary: 'Boots the program in the browser; nothing installs.',
		mocked: true
	},
	{
		kind: 'gallery',
		label: 'Gallery',
		summary: 'Images with a lightbox and deep zoom.',
		mocked: true
	},
	{
		kind: 'data',
		label: 'Data room',
		summary: 'Table and tree previews of structured files.',
		mocked: true
	},
	{
		kind: 'web',
		label: 'Web capture',
		summary: 'Captured URLs, with replay in the Wayback Machine.',
		mocked: true
	},
	{ kind: 'collection', label: 'Shelf', summary: 'Member items of a collection.', mocked: true },
	{
		kind: 'files',
		label: 'File list',
		summary: 'Every file with its format, size and download.',
		mocked: true
	}
];
