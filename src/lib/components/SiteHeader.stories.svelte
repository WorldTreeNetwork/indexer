<script module lang="ts">
	import { expect } from 'storybook/test';
	import preview from '../../../.storybook/preview';
	import SiteHeader from './SiteHeader.svelte';

	const { Story } = preview.meta({ component: SiteHeader });
</script>

<!-- On the home page: no room is marked. -->
<Story name="Home" args={{ current: '/', mesh: 'off' }} />

<!-- In the catalogue, sharing in the mesh. -->
<Story
	name="Catalogue, sharing"
	args={{ current: '/search', mesh: 'joined' }}
	play={async ({ canvas }) => {
		await expect(canvas.getByRole('link', { name: 'Catalogue' })).toHaveAttribute(
			'aria-current',
			'page'
		);
	}}
/>

<!-- Joining the mesh. -->
<Story name="Connecting" args={{ current: '/ledger', mesh: 'connecting' }} />
