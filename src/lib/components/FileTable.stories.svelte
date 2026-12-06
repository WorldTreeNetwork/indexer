<script module lang="ts">
	import { expect } from 'storybook/test';
	import preview from '../../../.storybook/preview';
	import FileTable from './FileTable.svelte';
	import { getDetail } from '#lib/indexer/mock.ts';

	const { Story } = preview.meta({ component: FileTable });
	const film = getDetail('nosferatu_1922')!;
	const data = getDetail('noaa_ghcn_daily_2023')!;
</script>

<!-- A film: originals first; the derived files are hidden until asked for. -->
<Story
	name="Film"
	args={{ identifier: film.identifier, files: film.files }}
	play={async ({ canvas, userEvent }) => {
		const before = canvas.getAllByRole('row').length;
		await userEvent.click(canvas.getByRole('checkbox', { name: 'Show derived files' }));
		await expect(canvas.getAllByRole('row').length).not.toBe(before);
	}}
/>

<!-- A dataset. -->
<Story name="Dataset" args={{ identifier: data.identifier, files: data.files }} />

<!-- An item with no files listed. -->
<Story name="Empty" args={{ identifier: 'prelinger', files: [] }} />
