/**
 * Mock of the index server for the website mockup. Same shapes as the real
 * routes; swap these functions for fetches against the server when wiring.
 *
 *   search      → GET /api?t=search (Torznab) or a JSON search route
 *   getRecord   → GET /v1/items/{identifier}
 *   byInfohash  → GET /v1/infohash/{hex}
 *   getDetail   → record + https://archive.org/metadata/{identifier}
 *   getLedger   → GET /healthz + GET /manifest
 *   getSwarm    → tracker scrape
 */
import { INFOHASH_RE } from './format.ts';
import type {
	IndexRecord,
	ItemDetail,
	ItemFile,
	Ledger,
	Mediatype,
	MeshStatus,
	SearchQuery,
	SearchResult,
	SegmentRow,
	Swarm
} from './types.ts';

/** Deterministic 40-hex stand-in for an infohash. */
function fakeHash(seed: string, len = 40): string {
	let out = '';
	let h = 0x811c9dc5;
	for (let round = 0; out.length < len; round++) {
		for (let i = 0; i < seed.length; i++) {
			h ^= seed.charCodeAt(i) + round;
			h = Math.imul(h, 0x01000193) >>> 0;
		}
		out += h.toString(16).padStart(8, '0');
	}
	return out.slice(0, len);
}

function seeded(seed: string): number {
	return parseInt(fakeHash(seed, 8), 16) / 0xffffffff;
}

type Seed = [
	identifier: string,
	title: string,
	mediatype: Mediatype,
	sizeMiB: number,
	collections: string[]
];

const SEEDS: Seed[] = [
	// texts
	[
		'alicesadventures00carr',
		"Alice's Adventures in Wonderland",
		'texts',
		38,
		['americana', 'childrenslibrary']
	],
	[
		'originofspecies00darw',
		'On the Origin of Species by Means of Natural Selection',
		'texts',
		112,
		['americana', 'biodiversity']
	],
	['leavesofgrass00whit', 'Leaves of Grass', 'texts', 64, ['americana']],
	[
		'federalistpapers00hami',
		'The Federalist Papers',
		'texts',
		51,
		['americana', 'library_of_congress']
	],
	[
		'popularmechanics1934',
		'Popular Mechanics, March 1934',
		'texts',
		96,
		['pulpmagazinearchive', 'periodicals']
	],
	[
		'astoundingscience1939',
		'Astounding Science Fiction, July 1939',
		'texts',
		88,
		['pulpmagazinearchive']
	],
	['bookofkells00tcd', 'The Book of Kells (facsimile)', 'texts', 1430, ['manuscripts']],
	[
		'wpaguide_california',
		'California: A Guide to the Golden State (WPA)',
		'texts',
		205,
		['americana']
	],
	// movies
	[
		'night_of_the_living_dead',
		'Night of the Living Dead (1968)',
		'movies',
		1180,
		['feature_films', 'horror']
	],
	['his_girl_friday', 'His Girl Friday (1940)', 'movies', 1640, ['feature_films', 'comedy_films']],
	[
		'nosferatu_1922',
		'Nosferatu: A Symphony of Horror (1922)',
		'movies',
		990,
		['silent_films', 'feature_films']
	],
	['duck_and_cover_1951', 'Duck and Cover (1951)', 'movies', 96, ['prelinger', 'ephemera']],
	[
		'prelinger_reel_0712',
		'Prelinger Archives: To New Horizons (1940)',
		'movies',
		310,
		['prelinger']
	],
	[
		'apollo11_eva_footage',
		'Apollo 11: Lunar Surface EVA, Full 16mm',
		'movies',
		4820,
		['nasa', 'apollo']
	],
	[
		'tvnews_sfgov_19940312',
		'San Francisco Board of Supervisors, 1994-03-12',
		'movies',
		2210,
		['tvarchive', 'television']
	],
	// audio
	[
		'apollo11_mission_audio',
		'Apollo 11 Mission Audio, Complete Air-to-Ground Loop',
		'audio',
		7400,
		['nasa', 'apollo']
	],
	[
		'otr_shadow_crime_does_not_pay',
		'The Shadow: Old Time Radio, Complete Run',
		'audio',
		3100,
		['oldtimeradio']
	],
	[
		'librivox_moby_dick',
		'Moby Dick (LibriVox audiobook, unabridged)',
		'audio',
		690,
		['librivoxaudio']
	],
	[
		'78_rhapsody-in-blue_gershwin',
		'Rhapsody in Blue, Paul Whiteman Orchestra (78rpm)',
		'audio',
		34,
		['georgeblood', '78rpm']
	],
	[
		'field_recordings_lomax_1937',
		'Alan Lomax Field Recordings, Kentucky 1937',
		'audio',
		420,
		['folk', 'field_recordings']
	],
	// etree
	[
		'gd1977-05-08.sbd.hicks',
		'Grateful Dead Live at Barton Hall, Cornell University on 1977-05-08',
		'etree',
		1350,
		['GratefulDead', 'etree']
	],
	[
		'phish1997-12-31.mtx',
		'Phish Live at Madison Square Garden on 1997-12-31',
		'etree',
		1890,
		['etree']
	],
	[
		'mmj2004-10-29.flac16',
		'My Morning Jacket Live at Fillmore on 2004-10-29',
		'etree',
		960,
		['MyMorningJacket', 'etree']
	],
	// software
	[
		'msdos_Oregon_Trail_The_1990',
		'The Oregon Trail (1990) [MS-DOS]',
		'software',
		2.1,
		['softwarelibrary_msdos_games']
	],
	[
		'msdos_Prince_of_Persia_1990',
		'Prince of Persia (1990) [MS-DOS]',
		'software',
		0.7,
		['softwarelibrary_msdos_games']
	],
	[
		'win3_SimCity_2000',
		'SimCity 2000 (1994) [Windows 3.x]',
		'software',
		18,
		['softwarelibrary_win3']
	],
	['amiga_Lemmings_1991', 'Lemmings (1991) [Amiga]', 'software', 0.9, ['softwarelibrary_amiga']],
	['gnu_emacs_18_59', 'GNU Emacs 18.59 source', 'software', 3.4, ['opensource']],
	// image
	['nasa_earthrise_as08', 'Earthrise, Apollo 8 (AS08-14-2383)', 'image', 48, ['nasa', 'apollo']],
	[
		'sanborn_sf_1905',
		'Sanborn Fire Insurance Maps of San Francisco, 1905',
		'image',
		3800,
		['maps', 'americana']
	],
	['wpa_posters_collection', 'WPA Posters, 1936–1943', 'image', 620, ['library_of_congress']],
	[
		'flickr_commons_brooklyn_museum',
		'Brooklyn Museum: Egyptian Collection Photographs',
		'image',
		1100,
		['flickrcommons']
	],
	// data
	[
		'census1940_enumeration',
		'United States Census 1940, Enumeration District Descriptions',
		'data',
		18900,
		['census']
	],
	[
		'wikidata_dump_20240101',
		'Wikidata JSON dump, 2024-01-01',
		'data',
		102400,
		['wikimediadownloads']
	],
	[
		'noaa_ghcn_daily_2023',
		'NOAA GHCN-Daily Climate Records, 2023',
		'data',
		4100,
		['noaa', 'scientific_data']
	],
	// web
	[
		'geocities_archive_2009',
		'GeoCities Archive (2009 rescue crawl)',
		'web',
		652000,
		['archiveteam']
	],
	[
		'archiveteam_yahoo_answers',
		'Archive Team: Yahoo! Answers Grab',
		'web',
		210000,
		['archiveteam']
	],
	// collections
	['prelinger', 'Prelinger Archives', 'collection', 0, ['movies']],
	['GratefulDead', 'Grateful Dead', 'collection', 0, ['etree']],
	['nasa', 'NASA Images and Media', 'collection', 0, ['spacecraft']],
	// unclassified
	['misc_upload_8f2a', 'Untitled Upload (no mediatype)', '', 12, ['opensource']]
];

/** Long runs so paging has something to page through. */
function series(): Seed[] {
	const out: Seed[] = [];
	const shadow = [
		'The Death House Rescue',
		'The Silent Avenger',
		'The Temple Bells',
		'The Hypnotized Audience',
		'The Firebug',
		'The Laughing Corpse',
		'The White Legion',
		'The Phantom Voice',
		'The Society of the Living Dead',
		'The Ghost of Captain Bayloe',
		'The Three Ghosts',
		'The Black Abbot',
		'Murder by the Sea',
		'The Plot That Failed',
		'Ghost Town',
		'Prelude to Terror',
		'The Creeper',
		'The Man Who Was Death',
		'Death Rides the Highway',
		'The Cat That Killed',
		'The Bride of Death',
		'The Return of the Phantom',
		'Danger in the Dark',
		'The Gibbering Things',
		'Murder in the Death House',
		'The Leper Murders',
		'Etched with Acid',
		'Night Without End',
		'The Comic Strip Killer',
		'Death on the Bridge',
		'The Isle of Fear',
		'The Shadow Challenged',
		'The Witch Hunt',
		'The Unburied Dead'
	];
	shadow.forEach((t, i) => {
		const n = String(i + 1).padStart(3, '0');
		out.push([
			`otr_the_shadow_e${n}`,
			`The Shadow: ${t}`,
			'audio',
			6 + (i % 5),
			['oldtimeradio', 'theshadow']
		]);
	});
	for (let day = 1; day <= 9; day++) {
		out.push([
			`apollo11_flight_journal_day${day}`,
			`Apollo 11 Flight Journal, Day ${day}`,
			'texts',
			14 + day,
			['nasa', 'apollo']
		]);
	}
	for (let reel = 1; reel <= 14; reel++) {
		const n = String(reel).padStart(4, '0');
		out.push([
			`prelinger_industrial_${n}`,
			`Prelinger Archives: Industrial Film Reel ${reel}`,
			'movies',
			120 + reel * 7,
			['prelinger', 'ephemera']
		]);
	}
	return out;
}

const MiB = 1024 * 1024;

export const RECORDS: IndexRecord[] = [...SEEDS, ...series()]
	.map(([identifier, title, mediatype, sizeMiB, collections]) => ({
		identifier,
		infohash: fakeHash(identifier),
		title,
		size: Math.round(sizeMiB * MiB),
		mediatype,
		collections
	}))
	// The index answers in ascending identifier byte order, not by relevance.
	.sort((a, b) => (a.identifier < b.identifier ? -1 : a.identifier > b.identifier ? 1 : 0));

const BY_ID = new Map(RECORDS.map((r) => [r.identifier, r]));

/** Lowercase alphanumeric tokens, the index's title tokenizer. */
export function tokenize(text: string): string[] {
	return text.toLowerCase().match(/[\p{L}\p{N}]+/gu) ?? [];
}

export function search(query: SearchQuery): SearchResult {
	const q = query.q.trim();
	const perPage = Math.min(Math.max(query.perPage, 1), 100);
	const page = Math.max(query.page, 1);
	const type = query.mediatype ?? 'all';

	let matches: IndexRecord[];
	let exact: SearchResult['exact'];

	if (INFOHASH_RE.test(q)) {
		matches = byInfohash(q);
		exact = 'infohash';
	} else if (BY_ID.has(q)) {
		matches = [BY_ID.get(q)!];
		exact = 'identifier';
	} else {
		const terms = tokenize(q);
		matches =
			terms.length === 0
				? []
				: RECORDS.filter((r) => {
						const words = new Set(tokenize(r.title));
						return terms.every((t) => words.has(t));
					});
	}

	if (type !== 'all') matches = matches.filter((r) => r.mediatype === type);

	const start = (page - 1) * perPage;
	return {
		records: matches.slice(start, start + perPage),
		total: matches.length,
		totalIsLowerBound: false,
		exact,
		page,
		perPage
	};
}

/** Counts per mediatype for the filter rail, under the same query. */
export function facetCounts(q: string): Record<string, number> {
	const counts: Record<string, number> = { all: 0 };
	for (let page = 1; ; page++) {
		const res = search({ q, page, perPage: 100, mediatype: 'all' });
		for (const r of res.records) counts[r.mediatype] = (counts[r.mediatype] ?? 0) + 1;
		counts.all = res.total;
		if (page * 100 >= res.total) break;
	}
	return counts;
}

export function getRecord(identifier: string): IndexRecord | undefined {
	return BY_ID.get(identifier);
}

export function byInfohash(hex: string): IndexRecord[] {
	const h = hex.toLowerCase();
	return RECORDS.filter((r) => r.infohash === h);
}

function file(
	name: string,
	format: string,
	sizeMiB: number,
	extra: Partial<ItemFile> = {}
): ItemFile {
	return { name, format, size: Math.round(sizeMiB * MiB), ...extra };
}

const DESCRIPTIONS: Partial<Record<Mediatype, string>> = {
	texts:
		'Digitized from the original volume. Page images, OCR text and derived formats are included.',
	movies: 'Transferred from the original film elements. This film is in the public domain.',
	audio:
		'Digitized recording. Tracks are provided as lossless originals with MP3 and Ogg derivatives.',
	etree:
		'Soundboard source. Lineage: SBD > Cassette Master > DAT > CD > EAC > FLAC. Taped and transferred by fans; trade freely, never sell.',
	software:
		'This program runs in your browser through emulation. Nothing is installed on your computer.',
	image: 'High-resolution scans of the originals. Zoom in to see full detail.',
	data: 'Dataset as published by the originating institution, with documentation.',
	web: 'WARC files from a web crawl. Captures replay in the Wayback Machine.',
	collection: 'A collection of items held by the archive.',
	'': 'This item has no mediatype. Its files are listed with the viewer for each format.'
};

function filesFor(r: IndexRecord): ItemFile[] {
	const id = r.identifier;
	switch (r.mediatype) {
		case 'texts':
			return [
				file(`${id}_jp2.zip`, 'Single Page Processed JP2 ZIP', (r.size / MiB) * 0.7),
				file(`${id}.pdf`, 'Text PDF', (r.size / MiB) * 0.22),
				file(`${id}.epub`, 'EPUB', 1.4),
				file(`${id}_djvu.txt`, 'DjVuTXT', 0.6),
				file(`${id}_abbyy.gz`, 'Abbyy GZ', 4.2),
				file(`${id}_meta.xml`, 'Metadata', 0.01)
			];
		case 'movies':
			return [
				file(`${id}.mpeg`, 'MPEG2', (r.size / MiB) * 0.6),
				file(`${id}.mp4`, 'h.264', (r.size / MiB) * 0.25, { length: 5760, original: `${id}.mpeg` }),
				file(`${id}.ogv`, 'Ogg Video', (r.size / MiB) * 0.12, {
					length: 5760,
					original: `${id}.mpeg`
				}),
				file(`${id}.en.srt`, 'SubRip', 0.1),
				file(`${id}.thumbs/${id}_000001.jpg`, 'Thumbnail', 0.02)
			];
		case 'audio':
		case 'etree': {
			const tracks =
				r.mediatype === 'etree'
					? [
							'Minglewood Blues',
							'Loser',
							'El Paso',
							'They Love Each Other',
							'Jack Straw',
							'Deal',
							'Lazy Lightning',
							'Supplication',
							'Brown Eyed Women',
							'Scarlet Begonias',
							'Fire on the Mountain',
							'Estimated Prophet',
							'St. Stephen',
							'Not Fade Away',
							'Morning Dew',
							'One More Saturday Night'
						]
					: ['Part One', 'Part Two', 'Part Three', 'Part Four', 'Part Five', 'Part Six'];
			const files: ItemFile[] = [];
			tracks.forEach((t, i) => {
				const n = String(i + 1).padStart(2, '0');
				const len = 180 + Math.round(seeded(id + t) * 600);
				const base = `${id}_t${n}`;
				files.push(file(`${base}.flac`, 'Flac', len * 0.09, { length: len, title: t }));
				files.push(
					file(`${base}.mp3`, 'VBR MP3', len * 0.024, {
						length: len,
						title: t,
						original: `${base}.flac`
					})
				);
				files.push(
					file(`${base}.ogg`, 'Ogg Vorbis', len * 0.02, {
						length: len,
						title: t,
						original: `${base}.flac`
					})
				);
			});
			if (r.mediatype === 'etree') {
				files.push(file(`${id}.txt`, 'Text', 0.004));
				files.push(file(`${id}.ffp`, 'Checksums', 0.001));
			}
			files.push(file(`${id}_spectrogram.png`, 'Spectrogram', 0.3));
			return files;
		}
		case 'software':
			return [
				file(`${id}.zip`, 'ZIP', r.size / MiB),
				file(`${id}_screenshot.png`, 'PNG', 0.08),
				file(`${id}.jsdos`, 'Emulator Bundle', (r.size / MiB) * 1.05)
			];
		case 'image':
			return Array.from({ length: 9 }, (_, i) =>
				file(`${id}_${String(i + 1).padStart(3, '0')}.jp2`, 'JPEG 2000', r.size / MiB / 18)
			).flatMap((f) => [
				f,
				file(f.name.replace('.jp2', '.jpg'), 'JPEG', f.size / MiB / 6, { original: f.name })
			]);
		case 'data':
			return [
				file(`${id}.csv.gz`, 'CSV', (r.size / MiB) * 0.4),
				file(`${id}_sample.csv`, 'CSV', 0.2),
				file(`${id}_schema.json`, 'JSON', 0.01),
				file(`${id}.parquet`, 'Parquet', (r.size / MiB) * 0.3),
				file('README.txt', 'Text', 0.01)
			];
		case 'web':
			return Array.from({ length: 6 }, (_, i) =>
				file(`${id}-${String(i).padStart(5, '0')}.warc.gz`, 'WARC', r.size / MiB / 7)
			).concat([file(`${id}.cdx.gz`, 'CDX Index', r.size / MiB / 70)]);
		case 'collection':
			return [];
		default:
			return [file(`${id}.bin`, 'Unknown', r.size / MiB), file('notes.txt', 'Text', 0.001)];
	}
}

const CREATORS: Record<string, string> = {
	alicesadventures00carr: 'Lewis Carroll',
	originofspecies00darw: 'Charles Darwin',
	leavesofgrass00whit: 'Walt Whitman',
	night_of_the_living_dead: 'George A. Romero',
	nosferatu_1922: 'F. W. Murnau',
	'gd1977-05-08.sbd.hicks': 'Grateful Dead',
	librivox_moby_dick: 'Herman Melville; read by LibriVox volunteers'
};

export function getDetail(identifier: string): ItemDetail | undefined {
	const r = BY_ID.get(identifier);
	if (!r) return undefined;
	const members =
		r.mediatype === 'collection'
			? RECORDS.filter((m) => m.collections.includes(r.identifier)).map((m) => m.identifier)
			: undefined;
	return {
		...r,
		description: DESCRIPTIONS[r.mediatype] ?? '',
		creator: CREATORS[r.identifier],
		date: r.title.match(/\b(1[89]\d\d|20\d\d)(-\d\d-\d\d)?\b/)?.[0],
		language: r.mediatype === 'texts' || r.mediatype === 'audio' ? 'English' : undefined,
		files: filesFor(r),
		members
	};
}

export function getLedger(): Ledger {
	return {
		sequence: 412,
		manifestId: fakeHash('manifest-412', 64),
		signedAt: '2026-12-06T04:00:12Z',
		publisherKey: fakeHash('publisher', 64),
		records: 129_357_278,
		segments: 33,
		chunks: 74_912,
		chunkSize: 256 * 1024,
		bytes: 19_637_272_576,
		indexInfohash: fakeHash('index-torrent-412')
	};
}

export function getSegments(): SegmentRow[] {
	const bounds = [
		'0',
		'19th_century',
		'a',
		'al',
		'ar',
		'b',
		'bo',
		'c',
		'ch',
		'co',
		'd',
		'e',
		'f',
		'g',
		'gr',
		'h',
		'i',
		'j',
		'k',
		'l',
		'm',
		'mi',
		'n',
		'o',
		'p',
		'pr',
		'r',
		's',
		'st',
		't',
		'u',
		'w',
		'z'
	];
	const rows: SegmentRow[] = [];
	for (let i = 0; i < 31; i++) {
		rows.push({
			seq: i + 1,
			kind: 'base',
			firstIdentifier: bounds[i],
			lastIdentifier: `${bounds[i + 1]}…`,
			entries: 4_000_000 - Math.round(seeded(`seg${i}`) * 200_000),
			chunks: 2_200 + Math.round(seeded(`segc${i}`) * 60)
		});
	}
	rows.push({
		seq: 40,
		kind: 'delta',
		firstIdentifier: '0-7-3',
		lastIdentifier: 'zx_spectrum_…',
		entries: 211_403,
		chunks: 118
	});
	rows.push({
		seq: 41,
		kind: 'delta',
		firstIdentifier: '00_ark_…',
		lastIdentifier: 'zz_top_live_…',
		entries: 88_219,
		chunks: 51
	});
	return rows;
}

export function getSwarm(infohash: string): Swarm {
	const s = seeded(infohash);
	return {
		seeders: Math.round(s * 40),
		leechers: Math.round(seeded(infohash + 'l') * 8),
		completed: Math.round(s * 900)
	};
}

export const MESH_IDLE: MeshStatus = {
	state: 'off',
	peers: 0,
	chunksHeld: 0,
	bytesUp: 0,
	bytesDown: 0,
	bytesFromSeed: 0
};

export const MESH_JOINED: MeshStatus = {
	state: 'joined',
	peers: 7,
	chunksHeld: 214,
	bytesUp: 41_943_040,
	bytesDown: 48_234_496,
	bytesFromSeed: 7_340_032
};

/** The server's public endpoints, as an operator would configure them. */
export const ENDPOINTS = {
	origin: 'https://catalog.worldtree.network',
	torznab: 'https://catalog.worldtree.network/api',
	announceHttp: 'https://catalog.worldtree.network/announce',
	announceUdp: 'udp://catalog.worldtree.network:6969/announce',
	indexTorrent: 'https://catalog.worldtree.network/index.torrent',
	indexMagnet: 'https://catalog.worldtree.network/index.magnet',
	mesh: 'wss://catalog.worldtree.network/mesh/v1'
};

export const TRACKERS = [ENDPOINTS.announceUdp, ENDPOINTS.announceHttp];
