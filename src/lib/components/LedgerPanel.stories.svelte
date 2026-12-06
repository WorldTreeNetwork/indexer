<script module lang="ts">
	import preview from '../../../.storybook/preview';
	import LedgerPanel from './LedgerPanel.svelte';
	import { getLedger } from '#lib/indexer/mock.ts';

	const { Story } = preview.meta({ component: LedgerPanel });
</script>

<!-- The four figures on the home page. -->
<Story name="Summary" args={{ ledger: getLedger(), variant: 'summary' }} />

<!-- The register page: keys, roots and signatures too. -->
<Story name="Full" args={{ ledger: getLedger(), variant: 'full' }} />
