import { describe, it, expect, vi } from 'vitest';
import { getDetail, getLoanAvailability } from './archive';
const record = {
	identifier: 'book',
	title: 'Signed title',
	mediatype: 'texts' as const,
	size: 12,
	collections: [],
	infohash: 'a'.repeat(40)
};
describe('Archive status', () => {
	it.each([404, 410, 503, 403])('distinguishes HTTP %s from confirmed absence', async (status) => {
		const result = await getDetail(record, vi.fn().mockResolvedValue(new Response('', { status })));
		expect(result.extras.missing).toBe(status === 404 || status === 410);
		expect(result.extras.unavailable).toBe(status !== 404 && status !== 410);
		expect(result.detail.infohash).toBe(record.infohash);
	});
	it('treats offline metadata as unavailable', async () => {
		expect(
			(await getDetail(record, vi.fn().mockRejectedValue(new Error('offline')))).extras
		).toMatchObject({ missing: false, unavailable: true });
	});
	it('distinguishes empty metadata from a normal item', async () => {
		expect(
			(await getDetail(record, vi.fn().mockResolvedValue(Response.json({})))).extras.missing
		).toBe(true);
		expect(
			(
				await getDetail(
					record,
					vi.fn().mockResolvedValue(Response.json({ metadata: { title: 'other' } }))
				)
			).detail.title
		).toBe(record.title);
	});
	it('loads public availability only for restricted items without credentials', async () => {
		const fetcher = vi
			.fn()
			.mockResolvedValueOnce(Response.json({ metadata: { 'access-restricted-item': 'true' } }))
			.mockResolvedValueOnce(
				Response.json({
					status: 'OK',
					lending_status: {
						available_to_browse: true,
						available_to_borrow: false,
						available_browsable_copies: 1,
						max_browsable_copies: 2
					}
				})
			);
		const result = await getDetail(record, fetcher);
		expect(result.extras).toMatchObject({
			restricted: true,
			missing: false,
			availability: {
				available_to_browse: true,
				available_to_borrow: false,
				available_browsable_copies: 1
			}
		});
		expect(fetcher.mock.calls[1][0]).toContain('action=availability&identifier=book');
		expect(fetcher.mock.calls[1][1]).toMatchObject({ credentials: 'omit' });
	});
	it('treats malformed availability as unknown', async () => {
		expect(
			await getLoanAvailability('book', vi.fn().mockResolvedValue(Response.json({ status: 'OK' })))
		).toBeNull();
	});
});
