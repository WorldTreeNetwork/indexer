import { describe, it, expect, vi } from 'vitest';
vi.mock('#lib/indexer/catalog.ts', () => ({ getRecord: vi.fn() }));
vi.mock('#lib/indexer/archive.ts', () => ({ getDetail: vi.fn(), getMembers: vi.fn() }));
import { getRecord } from '#lib/indexer/catalog.ts';
import { getDetail } from '#lib/indexer/archive.ts';
import { load } from './+page';
const record = {
	identifier: 'one',
	title: 'Signed title',
	mediatype: 'data' as const,
	size: 12,
	collections: ['data'],
	infohash: 'a'.repeat(40)
};
const event = (id: string) => ({ url: new URL(`https://example.org/item/?id=${id}`), fetch });
describe('record-first item load', () => {
	it('returns the signed record before metadata resolves', async () => {
		vi.mocked(getRecord).mockResolvedValue(record);
		let finish!: (value: Awaited<ReturnType<typeof getDetail>>) => void;
		vi.mocked(getDetail).mockReturnValue(
			new Promise((resolve) => {
				finish = resolve;
			})
		);
		const data = (await load(event('one') as never)) as {
			record: typeof record;
			enrichment: ReturnType<typeof getDetail>;
		};
		expect(data.record).toEqual(record);
		const value = {
			detail: { ...record, description: 'Arrived', files: [] },
			extras: { missing: false, restricted: false }
		};
		finish(value);
		expect(await data.enrichment).toMatchObject(value);
	});
	it('keeps missing catalogue identifiers as 404s', async () => {
		vi.mocked(getRecord).mockResolvedValue(undefined);
		await expect(load(event('absent') as never)).rejects.toMatchObject({ status: 404 });
		await expect(load(event('') as never)).rejects.toMatchObject({ status: 404 });
	});
});
