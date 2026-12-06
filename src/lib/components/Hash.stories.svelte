<script module lang="ts">
	import { expect } from 'storybook/test';
	import preview from '../../../.storybook/preview';
	import Hash from './Hash.svelte';

	const { Story } = preview.meta({ component: Hash });
	const infohash = '3151109f8c2d4e1a9b7f60c5d2e8a4b13f2ade9e87'.slice(0, 40);
</script>

<!-- An infohash, shortened in the middle, with its copy button. -->
<Story
	name="Infohash"
	args={{ value: infohash, label: 'infohash' }}
	play={async ({ canvas }) => {
		await expect(canvas.getByRole('button', { name: 'Copy infohash' })).toBeVisible();
		await expect(canvas.getByTitle(infohash)).toBeVisible();
	}}
/>

<!-- The whole value, as on the register page. -->
<Story name="Full value" args={{ value: infohash, label: 'infohash', keep: 0 }} />
