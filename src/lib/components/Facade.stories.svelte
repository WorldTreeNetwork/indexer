<script module lang="ts">
	import preview from '../../../.storybook/preview';
	import Facade from './Facade.svelte';

	const { Story } = preview.meta({ component: Facade });
</script>

<!-- The home page front: pediment, inscription, columns, and the search inside. -->
<Story
	name="Home"
	args={{ inscription: 'Free to all', kicker: 'The open stacks of the Internet Archive' }}
>
	{#snippet template(args)}
		<Facade {...args}>
			<h1 class="text-center font-serif text-5xl text-stone-50">
				Every work in the archive, catalogued in the open.
			</h1>
		</Facade>
	{/snippet}
</Story>

<!-- Only the inscription, with no kicker line. -->
<Story name="Inscription only" args={{ inscription: 'Knowledge is free' }}>
	{#snippet template(args)}
		<Facade {...args}>
			<p class="text-center text-stone-200">A shorter front.</p>
		</Facade>
	{/snippet}
</Story>
