import { render } from 'vitest-browser-svelte';
import { expect, it } from 'vitest';
import TorznabGuide from './TorznabGuide.svelte';

it('names Prowlarr, its settings and the limits, and claims no tracker', async () => {
	const screen = await render(TorznabGuide);
	await expect.element(screen.getByText(/Generic Torznab/)).toBeVisible();
	// Prowlarr appends the API path to the URL, so the URL is the bare origin.
	await expect
		.element(screen.getByText('https://catalog.worldtree.network', { exact: true }))
		.toBeVisible();
	await expect.element(screen.getByText('None. Leave it empty.')).toBeVisible();
	for (const number of ['2000', '3000', '4000', '5000', '7000', '8000']) {
		await expect.element(screen.getByRole('cell', { name: number })).toBeVisible();
	}
	await expect
		.element(screen.getByText(/Sonarr and Radarr will mostly fail to parse/))
		.toBeVisible();
	await expect.element(screen.getByText(/tracker/i)).not.toBeInTheDocument();
});
