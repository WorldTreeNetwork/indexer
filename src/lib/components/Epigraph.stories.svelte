<script module lang="ts">
	import { expect } from 'storybook/test';
	import preview from '../../../.storybook/preview';
	import Epigraph from './Epigraph.svelte';

	const quote =
		'Those who would give up Essential Liberty to purchase a little Temporary Safety, deserve neither Liberty nor Safety.';
	const attribution = 'Benjamin Franklin, 1755';
	const caption = 'These words hang on the wall at the Internet Archive.';

	const { Story } = preview.meta({
		component: Epigraph,
		args: { quote, attribution, caption }
	});
</script>

<!-- The line beside the privacy tenet. -->
<Story
	name="Franklin"
	play={async ({ canvas }) => {
		await expect(canvas.getByText(/Essential Liberty/)).toBeVisible();
		await expect(canvas.getByText(attribution)).toBeVisible();
		await expect(canvas.getByText(caption)).toBeVisible();
	}}
/>
