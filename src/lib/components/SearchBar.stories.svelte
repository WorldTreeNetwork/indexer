<script module lang="ts">
	import { expect } from 'storybook/test';
	import preview from '../../../.storybook/preview';
	import SearchBar from './SearchBar.svelte';

	const { Story } = preview.meta({ component: SearchBar });
</script>

<!-- The large search in the facade, on the dark nave. -->
<Story name="Grand" args={{ size: 'grand', ground: 'nave' }}>
	{#snippet template(args)}
		<div class="nave p-8"><SearchBar {...args} /></div>
	{/snippet}
</Story>

<!-- On the results page, holding the current query and type. -->
<Story
	name="Compact with query"
	args={{ size: 'compact', ground: 'nave', q: 'the shadow', mediatype: 'audio' }}
	play={async ({ canvas }) => {
		await expect(canvas.getByRole('searchbox')).toHaveValue('the shadow');
		await expect(canvas.getByRole('combobox')).toHaveValue('audio');
	}}
>
	{#snippet template(args)}
		<div class="nave p-6"><SearchBar {...args} /></div>
	{/snippet}
</Story>

<!-- On a light stone page. -->
<Story name="On stone" args={{ size: 'compact', ground: 'stone' }} />

<!-- Applied constraints travel with a changed search; paging identity does not. -->
<Story name="Library constraints" args={{ q: 'astronomy', year: '1900-1999', language: 'en' }} />
<!-- Title retry remains explicit on subsequent searches. -->
<Story name="Title retry" args={{ q: 'astronomy', mode: 'title' }} />
