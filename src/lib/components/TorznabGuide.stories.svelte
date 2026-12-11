<script module lang="ts">
	import { expect } from 'storybook/test';
	import preview from '../../../.storybook/preview';
	import TorznabGuide from './TorznabGuide.svelte';

	const { Story } = preview.meta({ component: TorznabGuide });
</script>

<!-- The register page: how to add the endpoint, and its limits. -->
<Story
	name="Prowlarr"
	play={async ({ canvas }) => {
		await expect(canvas.getByRole('heading', { name: 'Adding it to Prowlarr' })).toBeVisible();
		await expect(canvas.getByText(/Generic Torznab/)).toBeVisible();
		await expect(canvas.getByText('https://catalog.worldtree.network')).toBeVisible();
		await expect(canvas.getByText('None. Leave it empty.')).toBeVisible();
		for (const number of ['2000', '3000', '4000', '5000', '7000', '8000']) {
			await expect(canvas.getByRole('cell', { name: number })).toBeVisible();
		}
		await expect(canvas.getByText(/Sonarr and Radarr will mostly fail to parse/)).toBeVisible();
	}}
/>
