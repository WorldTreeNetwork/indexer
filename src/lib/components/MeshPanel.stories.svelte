<script module lang="ts">
	import { expect, fn } from 'storybook/test';
	import preview from '../../../.storybook/preview';
	import MeshPanel from './MeshPanel.svelte';
	import { MESH_IDLE, MESH_JOINED } from '#lib/indexer/mock.ts';

	const { Story } = preview.meta({ component: MeshPanel, args: { onjoin: fn(), onleave: fn() } });
</script>

<!-- Not sharing yet; joining is one click. -->
<Story
	name="Off"
	args={{ status: MESH_IDLE }}
	play={async ({ args, canvas, userEvent }) => {
		await userEvent.click(canvas.getByRole('button', { name: /Join and share/ }));
		await expect(args.onjoin).toHaveBeenCalled();
	}}
/>

<!-- Finding peers. -->
<Story name="Connecting" args={{ status: { ...MESH_IDLE, state: 'connecting' } }} />

<!-- Sharing, with figures for what came from peers and from the seed. -->
<Story
	name="Joined"
	args={{ status: MESH_JOINED }}
	play={async ({ args, canvas, userEvent }) => {
		await userEvent.click(canvas.getByRole('button', { name: /Leave/ }));
		await expect(args.onleave).toHaveBeenCalled();
	}}
/>

<!-- The one-line strip. -->
<Story name="Inline joined" args={{ status: MESH_JOINED, variant: 'inline' }} />
