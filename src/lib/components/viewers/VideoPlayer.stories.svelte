<script module lang="ts">
	import { expect } from 'storybook/test';
	import preview from '../../../../.storybook/preview';
	import VideoPlayer from './VideoPlayer.svelte';
	import { getDetail } from '#lib/indexer/mock.ts';

	const { Story } = preview.meta({ component: VideoPlayer });
	const film = getDetail('nosferatu_1922')!;
	const sources = film.files.filter((f) =>
		['h.264', 'Ogg Video', 'MPEG2', 'h.264 IA'].includes(f.format)
	);
</script>

<!-- Before play: the title card and the play button. -->
<Story
	name="Title card"
	args={{ title: film.title, sources, hasCaptions: true }}
	play={async ({ canvas, userEvent }) => {
		await userEvent.click(canvas.getByRole('button', { name: `Play ${film.title}` }));
		await expect(canvas.getByText('Now showing')).toBeVisible();
	}}
/>

<!-- A newsreel with one version and no captions. -->
<Story name="One version" args={{ title: 'Duck and Cover (1951)', sources: sources.slice(0, 1) }} />
