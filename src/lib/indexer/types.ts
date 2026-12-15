/**
 * Shapes the website reads. `IndexRecord` is exactly the server's Record JSON
 * (`GET /v1/items/{identifier}`, `GET /v1/infohash/{hex}`), so wiring the real
 * server in is a swap of `mock.ts` for a fetch client.
 *
 * Everything outside `IndexRecord` (files, description, dates, creators) is not
 * in the index: the index stores six fields. In the real site it comes from
 * archive.org's metadata API, or is absent. The detail page says which is which.
 */

/** Internet Archive mediatypes the index can hold. `''` is an item with none. */
export type Mediatype =
	| 'texts'
	| 'movies'
	| 'audio'
	| 'etree'
	| 'software'
	| 'image'
	| 'data'
	| 'web'
	| 'collection'
	| '';

/** One record as the index server returns it. */
export interface IndexRecord {
	identifier: string;
	/** v1 BitTorrent infohash, 40 lowercase hex characters. */
	infohash: string;
	title: string;
	/** Item size in bytes. */
	size: number;
	mediatype: Mediatype;
	collections: string[];
}

/** One file of an item. Comes from archive.org metadata, not the index. */
export interface ItemFile {
	name: string;
	format: string;
	size: number;
	/** Seconds, for audio and video. */
	length?: number;
	/** Track or part title, from metadata. */
	title?: string;
	/** The file this one was derived from, as archive.org records it. */
	original?: string;
}

/** What the detail page shows beyond the index record. */
export interface ItemDetail extends IndexRecord {
	description: string;
	creator?: string;
	date?: string;
	language?: string;
	files: ItemFile[];
	/** For collections: identifiers of a few members. */
	members?: string[];
}

export interface SearchQuery {
	year?: string;
	language?: string;
	mode?: 'title';
	identity?: string;
	q: string;
	mediatype?: Mediatype | 'all';
	page: number;
	perPage: number;
	/** `identifier` reorders the page on the client; the catalog only ranks by relevance. */
	sort?: SearchSort;
}

export type SearchSort = 'relevance' | 'identifier';

export interface SearchResult {
	records: IndexRecord[];
	/** Matches found: exact when ranked; a lower bound when the scan was cut at its window. */
	total: number;
	totalIsLowerBound: boolean;
	/** Set when the query was a 40-hex infohash or an exact identifier. */
	exact?: 'infohash' | 'identifier';
	page: number;
	perPage: number;
}

/** The signed manifest's summary (`GET /v1/catalog`). */
export interface Ledger {
	sequence: number;
	manifestId: string;
	signedAt: string;
	publisherKey: string;
	/** Segment entries summed (updates and deletions included). */
	records: number;
	segments: number;
	chunks: number;
	chunkSize: number;
	bytes: number;
	/** The catalogue torrent's infohash, when known. */
	indexInfohash?: string;
}

export interface SegmentRow {
	seq: number;
	/** Not in the manifest; the mockup's guess, omitted for a live catalog. */
	kind?: 'base' | 'delta';
	firstIdentifier: string;
	lastIdentifier: string;
	entries: number;
	chunks: number;
}

/** Tracker scrape for one infohash (`/scrape`). */
export interface Swarm {
	seeders: number;
	leechers: number;
	completed: number;
}

/** This browser's peer in the mesh (mesh-core per-session counters, summed). */
export interface MeshStatus {
	state: 'off' | 'connecting' | 'joined';
	peers: number;
	chunksHeld: number;
	bytesUp: number;
	bytesDown: number;
	bytesFromSeed: number;
}
