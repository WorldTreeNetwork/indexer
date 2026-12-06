<script module lang="ts">
	import preview from '../../../../.storybook/preview';
	import MediaViewer from './MediaViewer.svelte';
	import { getDetail, RECORDS } from '#lib/indexer/mock.ts';

	const { Story } = preview.meta({ component: MediaViewer });
	const d = (id: string) => getDetail(id)!;
</script>

<!-- Texts open in the book reader. -->
<Story name="Texts" args={{ detail: d('alicesadventures00carr') }} />

<!-- Moving image opens in the cinema. -->
<Story name="Moving image" args={{ detail: d('nosferatu_1922') }} />

<!-- Live music opens in the concert hall. -->
<Story name="Live music" args={{ detail: d('gd1977-05-08.sbd.hicks') }} />

<!-- Software boots in the emulator. -->
<Story name="Software" args={{ detail: d('msdos_Prince_of_Persia_1990') }} />

<!-- Images hang in the gallery. -->
<Story name="Images" args={{ detail: d('wpa_posters_collection') }} />

<!-- Data opens in the data room. -->
<Story name="Data" args={{ detail: d('noaa_ghcn_daily_2023') }} />

<!-- Web crawls open in the capture browser. -->
<Story name="Web" args={{ detail: d('geocities_archive_2009') }} />

<!-- A collection shows its shelf. -->
<Story
	name="Collection"
	args={{
		detail: d('prelinger'),
		members: RECORDS.filter((r) => r.collections.includes('prelinger')).slice(0, 9)
	}}
/>

<!-- No mediatype: the file list. -->
<Story name="Unclassified" args={{ detail: d('misc_upload_8f2a') }} />
