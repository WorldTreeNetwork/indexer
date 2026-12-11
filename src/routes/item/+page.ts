import { error } from '@sveltejs/kit';
import { getDetail, getMembers } from '#lib/indexer/archive.ts';
import { getRecord } from '#lib/indexer/catalog.ts';
import type { PageLoad } from './$types';

// One page per item would be 129 million files. The item is named in the
// query (/item/?id=<identifier>), so one prerendered shell serves them all and
// a static host needs no fallback rule. The page renders in the browser.
export const ssr = false;

export const load: PageLoad = async ({ url, fetch }) => {
	const identifier = url.searchParams.get('id') ?? '';
	if (!identifier) error(404, 'No item was named');
	const record = await getRecord(identifier, fetch);
	if (!record) error(404, `${identifier} is not in the catalogue`);
	const enrichment = Promise.all([
		getDetail(record, fetch),
		record.mediatype === 'collection'
			? getMembers(record.identifier, 24, fetch)
			: Promise.resolve({ members: [], total: 0 })
	]).then(([{ detail, extras }, shelf]) => ({
		detail,
		extras,
		members: shelf.members,
		membersTotal: shelf.total
	}));
	return { record, enrichment };
};
