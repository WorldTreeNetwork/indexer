<script module lang="ts">
	import { expect } from 'storybook/test';
	import preview from '../../../../.storybook/preview';
	import AudioPlayer from './AudioPlayer.svelte';
	import { getDetail } from '#lib/indexer/mock.ts';

	const { Story } = preview.meta({ component: AudioPlayer });
	const mp3 = (id: string) => getDetail(id)!.files.filter((f) => f.format === 'VBR MP3');
	const show = getDetail('gd1977-05-08.sbd.hicks')!;
</script>

<!-- A recording with its playlist. Choosing a track plays it. -->
<Story
	name="Gramophone"
	args={{ tracks: mp3('otr_shadow_crime_does_not_pay').slice(0, 8), mode: 'gramophone' }}
	play={async ({ canvas, userEvent }) => {
		const third = canvas.getAllByRole('button').find((b) => b.textContent?.trim().startsWith('3'))!;
		await userEvent.click(third);
		await expect(third).toHaveAttribute('aria-current', 'true');
		await expect(canvas.getByRole('button', { name: 'Pause' })).toBeVisible();
	}}
/>

<!-- A concert: the setlist in sets and encore, with the taper's notes. -->
<Story
	name="Concert"
	args={{
		tracks: mp3(show.identifier),
		mode: 'concert',
		notes: 'Soundboard source. Lineage: SBD > Cassette Master > DAT > CD > EAC > FLAC.'
	}}
/>

<!-- A single track. -->
<Story name="Single track" args={{ tracks: mp3('otr_the_shadow_e001').slice(0, 1) }} />
