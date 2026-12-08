<!--
	A short quotation in the house inscription: stone panel, gilt rule,
	carved capitals for the attribution. The words themselves stay in the
	reading face.
-->
<script lang="ts">
	interface Props {
		quote: string;
		attribution: string;
		caption: string;
	}

	let { quote, attribution, caption }: Props = $props();
</script>

<figure class="stone flex h-full flex-col justify-center gap-6 p-8">
	<blockquote>
		<p class="font-serif text-xl leading-snug text-ink-800 italic sm:text-2xl">“{quote}”</p>
	</blockquote>
	<figcaption class="flex flex-col gap-3">
		<p class="deco-rule max-w-xs text-xs" aria-hidden="true">◆</p>
		<p class="inscription text-[0.65rem] text-gilt-700">{attribution}</p>
		<p class="text-sm leading-relaxed text-ink-500">{caption}</p>
	</figcaption>
</figure>
