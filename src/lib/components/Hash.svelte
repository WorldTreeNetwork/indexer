<!-- A hash or key in mono, shortened in the middle, with a copy button for the full value. -->
<script lang="ts">
	import { shortHash } from '#lib/indexer/format.ts';

	interface Props {
		value: string;
		/** What the value is, for the copy button's accessible name. */
		label: string;
		/** Characters kept at each end; 0 shows the whole value. */
		keep?: number;
	}

	let { value, label, keep = 8 }: Props = $props();

	let copied = $state(false);

	async function copy() {
		try {
			await navigator.clipboard.writeText(value);
			copied = true;
			setTimeout(() => (copied = false), 1600);
		} catch {
			copied = false;
		}
	}
</script>

<span class="inline-flex max-w-full items-center gap-2 align-middle">
	<code class="truncate font-mono text-[0.8em] tracking-tight text-ink-700" title={value}>
		{keep === 0 ? value : shortHash(value, keep)}
	</code>
	<button
		type="button"
		onclick={copy}
		class="inscription shrink-0 border border-stone-400 px-1.5 py-0.5 text-[0.6rem] text-ink-500 hover:border-gilt-600 hover:text-gilt-700"
		aria-label={copied ? `${label} copied` : `Copy ${label}`}
	>
		{copied ? 'Copied' : 'Copy'}
	</button>
</span>
