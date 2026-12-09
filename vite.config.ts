import { svelteDevtools } from '@sveltejs/vite-devtools-svelte';
import { page_data } from '@mdsvex/plugin-page-data';
import { external_links } from '@mdsvex/plugin-external-links';
import { toc } from '@mdsvex/plugin-toc';
import { anchors } from '@mdsvex/plugin-anchors';
import { figures } from '@mdsvex/plugin-figures';
import { code_blocks } from '@mdsvex/plugin-code-blocks';
import { mdsvex } from 'mdsvex';
import { enhancedImages } from '@sveltejs/enhanced-img';
import tailwindcss from '@tailwindcss/vite';
import { defineConfig } from 'vitest/config';
import { playwright } from '@vitest/browser-playwright';
import adapter from '@sveltejs/adapter-static';
import { sveltekit } from '@sveltejs/kit/vite';

export default defineConfig({
	plugins: [
		svelteDevtools(),
		mdsvex({
			heading_ids: true,
			unwrap_images: true,
			plugins: [code_blocks(), figures(), anchors(), toc(), external_links(), page_data()]
		}),
		enhancedImages(),
		tailwindcss(),
		sveltekit({
			compilerOptions: {
				// Force runes mode for the project, except for libraries. Can be removed in svelte 6.
				runes: ({ filename }) =>
					filename.split(/[/\\]/).includes('node_modules') ? undefined : true,
				experimental: { async: true }
			},
			// Every route is prerendered. 404.html is the page a static host shows
			// for a path that is not in the build (mjolnir.toml: fallback = "404.html").
			adapter: adapter({ fallback: '404.html' }),
			experimental: { remoteFunctions: true, forkPreloads: true }
		})
	],
	test: {
		expect: { requireAssertions: true },
		projects: [
			{
				extends: './vite.config.ts',
				test: {
					name: 'client',
					browser: {
						enabled: true,
						provider: playwright(),
						instances: [{ browser: 'chromium', headless: true }]
					},
					include: ['src/**/*.svelte.{test,spec}.{js,ts}'],
					exclude: ['src/lib/server/**']
				}
			},

			{
				extends: './vite.config.ts',
				test: {
					name: 'server',
					environment: 'node',
					include: ['src/**/*.{test,spec}.{js,ts}'],
					exclude: ['src/**/*.svelte.{test,spec}.{js,ts}']
				}
			}
		]
	},
	server: {
		// Listen on the LAN so other machines can open http://archbox.local:5174
		// (or the LAN IP). 5173 is taken by another project on this box.
		host: true,
		port: 5174,
		allowedHosts: ['archbox.local'],
		// The site calls the catalog at /catalog in dev (src/lib/indexer/config.ts).
		// Default upstream is `bun run dev:catalog`; set CATALOG_UPSTREAM to use
		// another, e.g. https://catalog.worldtree.network.
		proxy: {
			'/catalog': {
				target: process.env.CATALOG_UPSTREAM ?? 'http://127.0.0.1:8787',
				changeOrigin: true,
				ws: true,
				rewrite: (path) => path.replace(/^\/catalog/, '')
			}
		},
		watch: {
			// The repo root is also the Rust workspace. Watching target/ never finishes.
			ignored: ['**/target/**']
		}
	},
	preview: { host: true, port: 4174, allowedHosts: ['archbox.local'] },
	devtools: { apply: 'serve', clientAuth: true }
});
