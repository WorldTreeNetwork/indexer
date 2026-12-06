<script module lang="ts">
	import { expect } from 'storybook/test';
	import preview from '../../../../.storybook/preview';
	import WebCapture from './WebCapture.svelte';

	const { Story } = preview.meta({ component: WebCapture });
</script>

<!-- Captured URLs; the filter narrows the list. -->
<Story
	name="Captures"
	play={async ({ canvas, userEvent }) => {
		await userEvent.type(canvas.getByRole('searchbox', { name: 'Filter captured URLs' }), 'Tokyo');
		await expect(canvas.getAllByRole('button', { name: /geocities\.com/ })).toHaveLength(1);
	}}
/>

<!-- A crawl with no captures listed. -->
<Story name="Empty" args={{ captures: [] }} />
