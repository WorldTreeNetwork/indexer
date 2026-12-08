import { describe, expect, it } from 'vitest';
import { archiveTorrentUrl, magnetUri } from './format.ts';

const INFOHASH = '0123456789abcdef0123456789abcdef01234567';

describe('archiveTorrentUrl', () => {
	it('points at the Archive’s own torrent file', () => {
		expect(archiveTorrentUrl('prelinger')).toBe(
			'https://archive.org/download/prelinger/prelinger_archive.torrent'
		);
	});

	it('encodes the identifier in both path segments', () => {
		expect(archiveTorrentUrl('a b')).toBe(
			'https://archive.org/download/a%20b/a%20b_archive.torrent'
		);
	});
});

describe('magnetUri', () => {
	it('lists xt, dn, the Archive trackers, the webseed, then the .torrent', () => {
		expect(magnetUri(INFOHASH, 'Night & Day', 'prelinger')).toBe(
			'magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567' +
				'&dn=Night%20%26%20Day' +
				'&tr=http%3A%2F%2Fbt1.archive.org%3A6969%2Fannounce' +
				'&tr=http%3A%2F%2Fbt2.archive.org%3A6969%2Fannounce' +
				'&ws=https%3A%2F%2Farchive.org%2Fdownload%2F' +
				'&xs=https%3A%2F%2Farchive.org%2Fdownload%2Fprelinger%2Fprelinger_archive.torrent'
		);
	});

	it('encodes a title and double-encodes an identifier inside xs', () => {
		expect(magnetUri(INFOHASH, 'café — live', 'a b')).toBe(
			'magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567' +
				'&dn=caf%C3%A9%20%E2%80%94%20live' +
				'&tr=http%3A%2F%2Fbt1.archive.org%3A6969%2Fannounce' +
				'&tr=http%3A%2F%2Fbt2.archive.org%3A6969%2Fannounce' +
				'&ws=https%3A%2F%2Farchive.org%2Fdownload%2F' +
				'&xs=https%3A%2F%2Farchive.org%2Fdownload%2Fa%2520b%2Fa%2520b_archive.torrent'
		);
	});

	it('does not carry this catalogue’s tracker', () => {
		const magnet = magnetUri(INFOHASH, 'Prelinger', 'prelinger');
		expect(magnet).not.toContain('worldtree');
		expect(magnet).not.toContain('udp:');
	});
});
