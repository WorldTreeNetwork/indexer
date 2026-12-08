import { error } from '@sveltejs/kit';
import { getDetail, getMembers } from '#lib/indexer/archive.ts';
import { getRecord } from '#lib/indexer/catalog.ts';
import type { PageLoad } from './$types';

// One page per item would be 129 million files: items render in the browser,
// served by the static fallback page.
export const prerender = false;
export const ssr = false;

export const load: PageLoad = async ({ params, fetch }) => {
	const record = await getRecord(params.identifier, fetch);
	if (!record) error(404, `${params.identifier} is not in the catalogue`);
	const [{ detail, extras }, shelf] = await Promise.all([
		getDetail(record, fetch),
		record.mediatype === 'collection'
			? getMembers(record.identifier, 24, fetch)
			: Promise.resolve({ members: [], total: 0 })
	]);
	return { detail, extras, members: shelf.members, membersTotal: shelf.total };
};
