import { render } from 'vitest-browser-svelte';
import { expect, it } from 'vitest';
import ItemRecordPage from './ItemRecordPage.svelte';
it('paints the record, enriches it, and ignores a stale response after navigation', async () => {
	const record = {
		identifier: 'one',
		title: 'First record',
		mediatype: 'data' as const,
		size: 1024,
		collections: ['public-data'],
		infohash: 'a'.repeat(40)
	};
	type Value = {
		detail: typeof record & { description: string; files: [] };
		extras: { missing: boolean; restricted: boolean };
		members: [];
		membersTotal: number;
	};
	let finish!: (value: Value) => void;
	const enrichment = new Promise<Value>((resolve) => {
		finish = resolve;
	});
	const screen = await render(ItemRecordPage, { record, enrichment });
	await expect.element(screen.getByRole('heading', { level: 1 })).toHaveTextContent('First record');
	await expect.element(screen.getByText('public-data', { exact: true })).toBeVisible();
	const next = { ...record, identifier: 'two', title: 'Second record' };
	const value = (r: typeof record, description: string): Value => ({
		detail: { ...r, description, files: [] },
		extras: { missing: false, restricted: false },
		members: [],
		membersTotal: 0
	});
	await screen.rerender({
		record: next,
		enrichment: Promise.resolve(value(next, 'Second description'))
	});
	await expect.element(screen.getByText('Second description')).toBeVisible();
	finish(value(record, 'Stale description'));
	await expect
		.element(screen.getByRole('heading', { level: 1 }))
		.toHaveTextContent('Second record');
	await expect.element(screen.getByText('Second description')).toBeVisible();
});

it('keeps the record visible when enrichment rejects', async () => {
	const record = {
		identifier: 'failed',
		title: 'Still signed',
		mediatype: 'data' as const,
		size: 1024,
		collections: [],
		infohash: 'b'.repeat(40)
	};
	let fail!: (reason: Error) => void;
	const enrichment = new Promise<never>((_resolve, reject) => {
		fail = reject;
	});
	const screen = await render(ItemRecordPage, { record, enrichment });
	fail(new Error('offline'));
	await expect
		.element(screen.getByRole('status'))
		.toHaveTextContent('Archive details could not be loaded.');
	await expect.element(screen.getByRole('heading', { level: 1 })).toHaveTextContent('Still signed');
});
