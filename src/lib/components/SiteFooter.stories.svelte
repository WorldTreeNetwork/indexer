<script module lang="ts">
	import { expect } from 'storybook/test';
	import preview from '../../../.storybook/preview';
	import SiteFooter from './SiteFooter.svelte';

	const { Story } = preview.meta({ component: SiteFooter });
</script>

<!-- The charter, the rooms, and the machine endpoints. -->
<Story
	name="Default"
	play={async ({ canvas }) => {
		await expect(canvas.getByText(/index\.torrent/)).toBeVisible();
		await expect(canvas.queryByText(/announce/)).not.toBeInTheDocument();
	}}
/>
