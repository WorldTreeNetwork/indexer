import { render } from 'vitest-browser-svelte';
import { expect, it } from 'vitest';
import ResultRow from './ResultRow.svelte';
import { getRecord } from '#lib/indexer/mock.ts';
import { thumbUrl } from '#lib/indexer/archive.ts';
import { magnetUri } from '#lib/indexer/format.ts';

it('loads a lazy thumbnail and preserves the row after failure, then retries a new identifier', async () => {
	const record = getRecord('nosferatu_1922')!;
	const screen = await render(ResultRow, { record });
	const image = document.querySelector('article img') as HTMLImageElement;
	expect(image.getAttribute('src')).toBe(thumbUrl(record.identifier));
	expect(image.loading).toBe('lazy');
	image.dispatchEvent(new Event('error'));
	await expect.element(image).not.toBeVisible();
	await expect.element(screen.getByRole('link', { name: record.title })).toBeVisible();
	await expect
		.element(screen.getByRole('link', { name: 'Magnet' }))
		.toHaveAttribute('href', magnetUri(record.infohash, record.title, record.identifier));
	const next = { ...record, identifier: 'another_identifier' };
	await screen.rerender({ record: next });
	const replacement = document.querySelector('article img') as HTMLImageElement;
	expect(replacement).not.toBe(image);
	expect(replacement.hidden).toBe(false);
	expect(replacement.getAttribute('src')).toBe(thumbUrl(next.identifier));
	image.dispatchEvent(new Event('error'));
	expect(replacement.hidden).toBe(false);
});

it('links each collection to its encoded item and updates links with the record', async () => {
	const record = {
		...getRecord('nosferatu_1922')!,
		collections: ['prelinger', 'a collection & more/#?']
	};
	const screen = await render(ResultRow, { record });
	await expect
		.element(screen.getByRole('link', { name: 'prelinger', exact: true }))
		.toHaveAttribute('href', '/item/?id=prelinger');
	const encoded = screen.getByRole('link', { name: record.collections[1], exact: true });
	await expect
		.element(encoded)
		.toHaveAttribute('href', '/item/?id=a%20collection%20%26%20more%2F%23%3F');
	await expect.element(encoded).toBeVisible();
	await expect
		.element(screen.getByRole('link', { name: 'Open', exact: true }))
		.toHaveAttribute('href', '/item/?id=nosferatu_1922');
	await screen.rerender({ record: { ...record, collections: ['next_collection'] } });
	await expect
		.element(screen.getByRole('link', { name: 'prelinger', exact: true }))
		.not.toBeInTheDocument();
	await expect
		.element(screen.getByRole('link', { name: 'next_collection', exact: true }))
		.toHaveAttribute('href', '/item/?id=next_collection');
	await screen.rerender({ record: { ...record, collections: [] } });
	await expect.element(screen.getByText(/^In /)).not.toBeInTheDocument();
});
