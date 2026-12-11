import { render } from 'vitest-browser-svelte';
import { expect, it } from 'vitest';
import SwarmPanel from './SwarmPanel.svelte';
const record = {
	identifier: 'book',
	title: 'Signed',
	mediatype: 'texts' as const,
	size: 12,
	collections: [],
	infohash: 'a'.repeat(40)
};
it('offers torrent and magnet only for a confirmed normal item', async () => {
	const screen = await render(SwarmPanel, {
		record,
		extras: { missing: false, restricted: false }
	});
	await expect.element(screen.getByRole('link', { name: 'Download .torrent' })).toBeVisible();
	await expect.element(screen.getByRole('link', { name: 'Open magnet link' })).toBeVisible();
	for (const extras of [
		{ missing: true, restricted: false },
		{ missing: false, restricted: true },
		{ missing: false, restricted: false, unavailable: true }
	]) {
		await screen.rerender({ record, extras });
		await expect
			.element(screen.getByRole('link', { name: 'Download .torrent' }))
			.not.toBeInTheDocument();
		await expect
			.element(screen.getByRole('link', { name: 'Open magnet link' }))
			.not.toBeInTheDocument();
		await expect.element(screen.getByText(record.infohash, { exact: true })).toBeVisible();
		await expect
			.element(screen.getByRole('link', { name: 'View at the Internet Archive' }))
			.toHaveAttribute('href', 'https://archive.org/details/book');
	}
});

it('shows public loan flags and copy counts without offering a torrent', async () => {
	const screen = await render(SwarmPanel, {
		record,
		extras: {
			missing: false,
			restricted: true,
			availability: {
				available_to_browse: true,
				available_to_borrow: false,
				available_browsable_copies: 1,
				max_browsable_copies: 2,
				available_borrowable_copies: 0,
				max_borrowable_copies: 0
			}
		}
	});
	await expect.element(screen.getByText('1 / 2', { exact: true })).toBeVisible();
	await expect.element(screen.getByText('0 / 0', { exact: true })).toBeVisible();
	await expect.element(screen.getByText('Yes', { exact: true })).toBeVisible();
	await expect.element(screen.getByText('No', { exact: true })).toBeVisible();
	await expect
		.element(screen.getByRole('link', { name: 'Download .torrent' }))
		.not.toBeInTheDocument();
});
