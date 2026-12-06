import { error } from '@sveltejs/kit';
import { RECORDS, getDetail, getRecord, getSwarm } from '#lib/indexer/mock.ts';
import type { EntryGenerator, PageLoad } from './$types';

/** Prerender a page for every item in the mock catalogue. */
export const entries: EntryGenerator = () => RECORDS.map((r) => ({ identifier: r.identifier }));

export const load: PageLoad = ({ params }) => {
	const detail = getDetail(params.identifier);
	if (!detail) error(404, `${params.identifier} is not in the catalogue`);
	const members = (detail.members ?? []).map((id) => getRecord(id)).filter((r) => r !== undefined);
	return { detail, members, swarm: getSwarm(detail.infohash) };
};
