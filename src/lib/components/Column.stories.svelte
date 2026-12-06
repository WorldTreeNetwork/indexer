<script module lang="ts">
	import preview from '../../../.storybook/preview';
	import Column from './Column.svelte';

	const { Story } = preview.meta({ component: Column });
</script>

<!-- The gilt column that flanks the facade on the dark nave. -->
<Story name="Gilt" args={{ tone: 'gilt', class: 'h-96 w-16' }} />

<!-- Limestone, for light grounds. -->
<Story name="Stone" args={{ tone: 'stone', class: 'h-96 w-16' }} />

<!-- Fewer flutes, as drawn at small sizes. -->
<Story name="Few flutes" args={{ tone: 'gilt', flutes: 3, class: 'h-48 w-10' }} />
