<script module lang="ts">
	import { expect } from 'storybook/test';
	import preview from '../../../../.storybook/preview';
	import DataRoom from './DataRoom.svelte';
	import { getDetail } from '#lib/indexer/mock.ts';

	const { Story } = preview.meta({ component: DataRoom });
	const noaa = getDetail('noaa_ghcn_daily_2023')!;
</script>

<!-- Opens on the sample CSV; the multi-gigabyte archive shows no preview. -->
<Story
	name="Dataset"
	args={{ files: noaa.files }}
	play={async ({ canvas, userEvent }) => {
		await expect(canvas.getByRole('table')).toBeVisible();
		await userEvent.click(canvas.getByRole('button', { name: /noaa_ghcn_daily_2023\.csv\.gz/ }));
		await expect(canvas.getByText(/too large or not a previewable format/)).toBeVisible();
	}}
/>

<!-- A CSV with its own header and rows. -->
<Story
	name="Given preview"
	args={{
		files: [{ name: 'census_sample.csv', format: 'CSV', size: 48_211 }],
		preview: {
			columns: ['county', 'population'],
			rows: [
				['Alameda', '513011'],
				['San Francisco', '634536']
			]
		}
	}}
/>
