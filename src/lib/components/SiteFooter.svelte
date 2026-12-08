<!-- The cornerstone: the charter, the public endpoints, the licence. -->
<script lang="ts">
	import { resolve } from '$app/paths';
	import { ENDPOINTS } from '#lib/indexer/config.ts';
</script>

<footer class="nave mt-24 border-t border-gilt-600/50">
	<div class="mx-auto grid max-w-6xl gap-10 px-4 py-12 sm:px-8 md:grid-cols-[1.4fr_1fr_1fr]">
		<div>
			<p class="inscription text-sm text-gilt-300">Free to all</p>
			<p class="mt-3 max-w-prose text-stone-300">
				A catalogue of the Internet Archive’s torrents, kept in the open. Anyone may read it, copy
				it or carry it. Nothing here requires an account, and no record is kept of what anyone
				reads.
			</p>
			<p class="mt-3 text-sm text-stone-400 italic">
				The works themselves live at the Internet Archive. This catalogue points to them.
			</p>
		</div>
		<div>
			<p class="inscription text-xs text-gilt-400">Rooms</p>
			<ul class="mt-3 space-y-1.5 text-stone-200">
				<li><a class="hover:text-gilt-300" href={resolve('/search')}>The catalogue</a></li>
				<li><a class="hover:text-gilt-300" href={resolve('/media')}>Every kind of media</a></li>
				<li><a class="hover:text-gilt-300" href={resolve('/ledger')}>The register</a></li>
			</ul>
		</div>
		<div>
			<p class="inscription text-xs text-gilt-400">For machines</p>
			<ul class="mt-3 space-y-1.5 font-mono text-xs break-all text-stone-300">
				<li>Torznab {ENDPOINTS.torznab}</li>
				<li>Tracker {ENDPOINTS.announceUdp}</li>
				<li>Catalogue {ENDPOINTS.indexTorrent}</li>
			</ul>
		</div>
	</div>
	<div class="border-t border-gilt-700/40 py-4 text-center">
		<p class="inscription text-[0.6rem] text-stone-500">Open source under the MIT licence</p>
	</div>
</footer>
