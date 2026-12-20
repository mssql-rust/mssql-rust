#!/usr/bin/env node
// Vendor the Lily Design System pieces this site uses.
//
// Lily's Svelte headless components and helpers are MIT licensed and also
// published to npm, but the local checkout runs ahead of the published
// packages, so the site vendors both from the sibling checkout and records
// the source commit plus each package's npm link in src/lib/lily/VENDOR.md.
//
// Source: $LILY if set, else ~/git/lilydesignsystem/lily-design-system.
// Run after Lily changes:  npm run sync:lily

import { cp, mkdir, readdir, rm, writeFile } from 'node:fs/promises';
import { execFileSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const siteRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const lily = resolve(process.env.LILY ?? join(homedir(), 'git', 'lilydesignsystem', 'lily-design-system'));

const headless = join(lily, 'lily-design-system-svelte-headless', 'components');
const themes = join(lily, 'themes');

if (!existsSync(headless)) {
	console.error(`No Lily checkout at ${lily}. Set LILY=/path/to/lily-design-system.`);
	process.exit(1);
}

// Only the components the site actually renders (plus IconButton/Listbox used
// internally by the vendored picker helpers). Add to this list rather than
// copying all 500+ — every vendored file is code this repo now carries.
// HeroHeadline, CodeBlock, Code and Grid are deliberately not vendored: each
// is just a plain <div> carrying an aria-label and a class name, so this site
// applies the same Lily class name (.hero-headline, .code-block, .code) to
// the right semantic HTML element directly instead (a classed <h1>, a
// <pre><code>) — see src/routes/+page.svelte.
const components = [
	'SkipLink',
	'Header',
	'Footer',
	'ArticleLayout',
	'Hero',
	'Card',
	'FeatureCard',
	'Badge',
	'ClipboardCopyButton',
	'ActionLink',
	'ButtonGroup',
	'InformationCallout',
	'IconButton',
	'Listbox'
];

// Shared TypeScript helper modules imported by the vendored components above.
const sharedHeadlessModules = [
	['dev-warning.ts', 'dev-warning.ts'],
	['select-text.ts', 'select-text.ts'],
	['Listbox/listbox-machine.ts', join('components', 'listbox-machine.ts')],
	['Listbox/typeahead.ts', join('components', 'typeahead.ts')],
	['Listbox/search-text.ts', join('components', 'search-text.ts')]
];

// Helper packages: [directory name, npm package name, files to copy].
const helperPackages = [
	[
		'lily-design-system-svelte-theme-picker',
		'@lilydesignsystem/svelte-theme-picker',
		['ThemePicker.svelte', 'theme-choice.ts', 'theme-color.ts', 'view-transition.ts']
	],
	[
		'lily-design-system-svelte-text-size-picker',
		'@lilydesignsystem/svelte-text-size-picker',
		['TextSizePicker.svelte']
	],
	[
		'lily-design-system-svelte-share-picker',
		'@lilydesignsystem/svelte-share-picker',
		['SharePicker.svelte']
	]
];

const HEADLESS_PACKAGE = '@lilydesignsystem/svelte-headless';
const npmUrl = (pkg) => `https://www.npmjs.com/package/${pkg}`;

const lilyDir = join(siteRoot, 'src', 'lib', 'lily');
await rm(lilyDir, { recursive: true, force: true });
await mkdir(join(lilyDir, 'components'), { recursive: true });
await mkdir(join(lilyDir, 'helpers'), { recursive: true });

for (const name of components) {
	const from = join(headless, name, `${name}.svelte`);
	if (!existsSync(from)) {
		console.error(`missing component: ${name}`);
		process.exit(1);
	}
	await cp(from, join(lilyDir, 'components', `${name}.svelte`));
}

for (const [srcRel, dstRel] of sharedHeadlessModules) {
	const from = join(headless, srcRel);
	if (!existsSync(from)) {
		console.error(`missing headless module: ${srcRel}`);
		process.exit(1);
	}
	await cp(from, join(lilyDir, dstRel));
}

await writeFile(
	join(lilyDir, 'components', 'index.js'),
	`${components.map((name) => `export { default as ${name} } from './${name}.svelte';`).join('\n')}\n`
);

for (const [dir, , files] of helperPackages) {
	const topLevel = join(lily, dir);
	const nested = join(lily, 'lily-design-system-svelte-helpers', dir);
	const pkgDir = existsSync(topLevel) ? topLevel : nested;
	for (const file of files) {
		const from = join(pkgDir, file);
		if (!existsSync(from)) {
			console.error(`missing helper file: ${dir}/${file}`);
			process.exit(1);
		}
		await cp(from, join(lilyDir, 'helpers', file));
	}
}

// Themes: light and dark, plus a couple of popular developer-tool themes.
const themeDir = join(siteRoot, 'static', 'themes');
await rm(themeDir, { recursive: true, force: true });
await mkdir(themeDir, { recursive: true });
const wanted = new Set(['light.css', 'dark.css', 'nord.css', 'dracula.css']);
const themeFiles = (await readdir(themes)).filter((n) => wanted.has(n)).sort();
for (const name of themeFiles) {
	await cp(join(themes, name), join(themeDir, name));
}

let commit = 'unknown';
try {
	commit = execFileSync('git', ['-C', lily, 'rev-parse', 'HEAD'], { encoding: 'utf8' }).trim();
} catch {
	// A tarball checkout has no git metadata; provenance is best-effort.
}

await writeFile(
	join(lilyDir, 'VENDOR.md'),
	`# Vendored Lily Design System

These files are copied verbatim from the Lily Design System (MIT licence) by
\`bin/sync-lily.mjs\`. Do not edit them here — change them upstream and re-run
\`npm run sync:lily\`.

- Source: <https://github.com/LilyDesignSystem>
- Commit: \`${commit}\`
- Components: ${components.join(', ')}, from [\`${HEADLESS_PACKAGE}\`](${npmUrl(HEADLESS_PACKAGE)}) on npm
- Helpers: ${helperPackages
		.map(([, pkg, files]) => `[${files[0].replace('.svelte', '')}](${npmUrl(pkg)})`)
		.join(', ')}
- Themes: \`static/themes/\` (${themeFiles.join(', ')})
`
);

console.log(
	`Vendored ${components.length} components, ${helperPackages.length} helpers, ${themeFiles.length} themes from ${lily} (${commit.slice(0, 9)}).`
);
