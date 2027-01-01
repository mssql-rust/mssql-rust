# Editing `mssql-rust.github.io/`

A SvelteKit static site (adapter-static), deployed to GitHub Pages at
https://mssql-rust.github.io/. It is not published anywhere else, and has no
relationship to crates.io publishing — see [`release.md`](release.md).

This directory is the source of truth, but editing it here does **not**
deploy anything by itself: `github.com/mssql-rust/mssql-rust.github.io` is a
separate, read-only export repo (GitHub Pages needs a repo literally named
`<org>.github.io`), and *its* push to `main` is what runs
[`.github/workflows/deploy.yml`](../mssql-rust.github.io/.github/workflows/deploy.yml).
Getting a change live means running `make github-pages` (from the
monorepo root) to derive that export via `git subtree push` — see
[`spec/monorepo-github-pages/index.md`](../spec/monorepo-github-pages/index.md).
Never edit the export directly; treat it the same way as any other
generated artifact.

## Toolchain

Node version is pinned in `.tool-versions` — see
[`spec/node-current-version/index.md`](../spec/node-current-version/index.md)
for the current value and where else it's recorded (`package.json`,
`deploy.yml`). If the ambient shell's `node -v` looks older, use
`mise exec -- npm ...` rather than assuming the pin is wrong. `npm ci` (not
`npm install`) in CI and when you want exactly the locked versions; use
plain `npm install` only when deliberately changing a dependency. Then run
`pnpm install --lockfile-only` so that `pnpm-lock.yaml` stays in step with
`package-lock.json`.

## Lily Design System vendoring

`src/lib/lily/` is vendored, not a dependency — copied in by
[`bin/sync-lily.mjs`](../mssql-rust.github.io/bin/sync-lily.mjs) from a
sibling checkout (`$LILY` or `~/git/lilydesignsystem/lily-design-system`),
because Lily's Svelte headless components/helpers aren't published to npm
and the local checkout runs ahead of what is. The source commit synced is
recorded in
[`src/lib/lily/VENDOR.md`](../mssql-rust.github.io/src/lib/lily/VENDOR.md).

- Don't hand-edit files under `src/lib/lily/` — re-run `npm run sync:lily`
  against an updated Lily checkout instead, so `VENDOR.md` stays truthful
  about what's actually vendored.
- Before re-syncing, check how far behind the vendored commit is (`git log
  <vendored-sha>..HEAD` in the Lily checkout) and skim what changed — a sync
  pulls in whatever Lily has done since, unreviewed, by design of the
  script.

## Dependency audit

`npm audit` findings against a devDependency's own transitive pin (not
something this project's `package.json` declares directly) may not have a
non-breaking upstream fix yet — check the resolved version
(`npm ls <package>`) and whether the *latest* version of the direct
dependency still pulls the vulnerable range before reaching for
`npm audit fix --force`, which often suggests a large downgrade instead of a
real fix. An `overrides` entry pinning just the transitive package to a
fixed, semver-adjacent version (as was previously done for `cookie` under
`@sveltejs/kit@2.x` before SvelteKit 3 upgraded its dependency) is usually
the safer move — verify the build and, if
the site actually uses the overridden package's behavior, the relevant
functionality still works after overriding.

## Keeping content in sync with the crate

The landing page (`src/routes/+page.svelte`) makes factual claims about the
`mssql` crate (feature list, version-support table, TLS/auth options). When
a crate change makes one of these claims stale — a new feature flag worth a
mention, a changed SQL Server version support matrix — update the page in
the same change, not as a follow-up. Cross-check against `../mssql/Cargo.toml`
and `../mssql/README.md` directly; don't trust your memory of what the crate
does.

`static/llms.json` and `static/llms.txt` are **not** copies of
`../mssql/llms.json`/`llms.txt` — they're site-appropriate versions whose
links resolve from this site's own domain. See
[`../spec/llms-json-and-llms-txt/index.md`](../spec/llms-json-and-llms-txt/index.md)
before touching either.

## Verifying a change

`npm run build` (needs `node_modules` — run `npm ci` first if absent) is the
real check: it's a static adapter, so a successful build is close to a
successful deploy. The build does not type-check, so also run `npm run
check`: it runs `svelte-kit sync` (regenerates generated types) and then
`svelte-check` over the `.svelte` and `.js` files that
[`jsconfig.json`](../mssql-rust.github.io/jsconfig.json) includes. An alias
added to `vite.config.js` needs a matching `paths` entry there.
