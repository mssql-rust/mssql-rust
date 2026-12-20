import adapter from '@sveltejs/adapter-static';
import { vitePreprocess } from '@sveltejs/vite-plugin-svelte';
import { sveltekit } from '@sveltejs/kit/vite';
import { fileURLToPath } from 'node:url';
import { defineConfig } from 'vite';

export default defineConfig({
	resolve: {
		alias: {
			'@lilydesignsystem/svelte-headless': fileURLToPath(
				new URL('./src/lib/lily/components/index.js', import.meta.url)
			)
		}
	},
	plugins: [
		sveltekit({
			// The vendored Lily components are written in TypeScript.
			preprocess: vitePreprocess(),

			// GitHub Pages serves plain files: prerender everything.
			adapter: adapter({
				pages: 'build',
				assets: 'build',
				fallback: '404.html',
				strict: true
			}),
			prerender: { handleHttpError: 'fail' }
		})
	]
});
