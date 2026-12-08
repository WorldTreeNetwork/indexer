<!--
	What the reader should know about how complete or ordered an answer is.
	A ranked answer is complete and in relevance order, so it carries no
	notice (apart from the depth cap). Anything else says why.
-->
<script lang="ts">
	import { formatCount } from '#lib/indexer/format.ts';
	import { RANKED_DEPTH } from '#lib/indexer/config.ts';
	import type { CatalogSearch } from '#lib/indexer/catalog.ts';

	interface Props {
		result: Pick<CatalogSearch, 'ranked' | 'truncated' | 'exact' | 'total' | 'totalIsLowerBound'>;
		/** How many ranked matches can be paged through. */
		depth?: number;
	}

	let { result, depth = RANKED_DEPTH }: Props = $props();

	const notices = $derived.by(() => {
		const out: { key: string; text: string }[] = [];
		if (result.truncated === 'busy') {
			out.push({ key: 'busy', text: 'The catalogue is busy. Try again in a moment.' });
		} else if (result.truncated === 'budget') {
			out.push({
				key: 'budget',
				text: 'This search reads too much of the catalogue at once. Add a word to narrow it.'
			});
		}
		if (result.truncated === 'depth') {
			out.push({
				key: 'depth',
				text: `Only the first ${formatCount(depth)} matches can be paged through. Add a word or pick a media type to narrow it.`
			});
		}
		if (result.exact) {
			out.push({
				key: 'exact',
				text: `${result.exact === 'infohash' ? 'Looked up by infohash.' : 'Exact identifier.'}${result.total === 0 ? ' Nothing in the catalogue has it.' : ''}`
			});
		} else if (!result.ranked && result.total > 0) {
			out.push({
				key: 'scan',
				text: `The relevance index is not ready, so these are in catalogue order${result.totalIsLowerBound ? ' and the counts cover only the first matches found' : ''}.`
			});
		}
		return out;
	});
</script>

{#each notices as n (n.key)}
	<p
		data-notice={n.key}
		class="mb-2 border-l-2 border-gilt-500 bg-gilt-300/20 px-4 py-2 text-sm text-ink-700"
	>
		{n.text}
	</p>
{/each}
