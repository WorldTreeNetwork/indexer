<script module lang="ts">
	import { expect, fn } from 'storybook/test';
	import preview from '../../../.storybook/preview';
	import MeshPanel from './MeshPanel.svelte';
	import { MESH_IDLE, MESH_JOINED } from '#lib/indexer/mock.ts';

	const { Story } = preview.meta({
		component: MeshPanel,
		args: { onpreview: fn(), onstop: fn() }
	});
</script>

<!-- Preview stopped. The figures are not a live connection. -->
<Story
	name="Stopped"
	args={{ status: MESH_IDLE }}
	play={async ({ args, canvas, userEvent }) => {
		await expect(canvas.getByText('Coming soon')).toBeVisible();
		await expect(canvas.getByText('These figures are a preview and are not live.')).toBeVisible();
		await expect(canvas.getByText('Not previewing')).toBeVisible();
		await userEvent.click(canvas.getByRole('button', { name: /^Preview$/ }));
		await expect(args.onpreview).toHaveBeenCalled();
	}}
/>

<!-- The preview is starting. Still not a connection. -->
<Story
	name="Starting"
	args={{ status: { ...MESH_IDLE, state: 'connecting' } }}
	play={async ({ args, canvas, userEvent }) => {
		await expect(canvas.getByText('Coming soon')).toBeVisible();
		await expect(canvas.getByText('Starting the preview…')).toBeVisible();
		await userEvent.click(canvas.getByRole('button', { name: 'Stop preview' }));
		await expect(args.onstop).toHaveBeenCalled();
	}}
/>

<!-- Preview running, with made-up figures. -->
<Story
	name="Running"
	args={{ status: MESH_JOINED }}
	play={async ({ args, canvas, userEvent }) => {
		await expect(canvas.getByText('Preview running')).toBeVisible();
		await expect(canvas.getByText(/Lightning Mesh/)).toBeVisible();
		await expect(canvas.getByText('These figures are a preview and are not live.')).toBeVisible();
		await userEvent.click(canvas.getByRole('button', { name: 'Stop preview' }));
		await expect(args.onstop).toHaveBeenCalled();
	}}
/>

<!-- The one-line strip, still marked as a preview. -->
<Story
	name="Inline running"
	args={{ status: MESH_JOINED, variant: 'inline' }}
	play={async ({ canvas }) => {
		await expect(canvas.getByText('Coming soon')).toBeVisible();
		await expect(canvas.getByText('These figures are a preview and are not live.')).toBeVisible();
		await expect(canvas.getByText('Preview running')).toBeVisible();
		await expect(canvas.queryByText(/Lightning Mesh/)).not.toBeInTheDocument();
	}}
/>
