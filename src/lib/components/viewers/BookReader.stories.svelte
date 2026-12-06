<script module lang="ts">
	import { expect } from 'storybook/test';
	import preview from '../../../../.storybook/preview';
	import BookReader from './BookReader.svelte';

	const { Story } = preview.meta({ component: BookReader });
</script>

<!-- At the cover; turning forward opens the first spread. -->
<Story
	name="Cover"
	args={{ title: "Alice's Adventures in Wonderland", creator: 'Lewis Carroll', pages: 214 }}
	play={async ({ canvas, userEvent }) => {
		await expect(canvas.getByRole('button', { name: /Previous/ })).toBeDisabled();
		await userEvent.click(canvas.getByRole('button', { name: /Next/ }));
		await expect(canvas.getByRole('button', { name: /Previous/ })).toBeEnabled();
	}}
/>

<!-- A short pamphlet. -->
<Story
	name="Short"
	args={{ title: 'The Federalist Papers, No. 10', creator: 'James Madison', pages: 8 }}
/>
