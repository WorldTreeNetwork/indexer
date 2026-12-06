<script module lang="ts">
	import { expect } from 'storybook/test';
	import preview from '../../../../.storybook/preview';
	import Emulator from './Emulator.svelte';

	const { Story } = preview.meta({ component: Emulator });
</script>

<!-- Powered off; powering on runs the boot lines. -->
<Story
	name="MS-DOS"
	args={{ title: 'Prince of Persia (1990) [MS-DOS]', platform: 'MS-DOS' }}
	play={async ({ canvas, userEvent }) => {
		await userEvent.click(canvas.getByRole('button', { name: /Power on/ }));
		await expect(
			await canvas.findByText(/Memory test/, undefined, { timeout: 3000 })
		).toBeVisible();
	}}
/>

<!-- An Amiga title. -->
<Story name="Amiga" args={{ title: 'Lemmings (1991)', platform: 'Amiga' }} />
