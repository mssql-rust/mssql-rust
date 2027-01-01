# Preparing a release

**An AI agent may decide a specific release is ready and publish it** — not
just prepare one for a human to sign off on. See
[`../../mssql/spec/ai-release-authorization/index.md`](../../mssql/spec/ai-release-authorization/index.md)
for the rule and the readiness gate that decision is conditioned on; this
checklist is the mechanics that authorization doesn't shortcut.

Publishing to crates.io runs via `.github/workflows/publish.yml`
(`workflow_dispatch`-only — never on a tag push or GitHub Release — using
crates.io trusted publishing via OIDC, no `CARGO_REGISTRY_TOKEN` secret to
manage). A maintainer or agent with repo access dispatches it by hand (`gh
workflow run publish.yml`, or the Actions tab) after confirming `Unreleased`
is ready and the full verification matrix is green for the commit being
released; running `cargo publish` directly from a clean checkout, per the
steps below, is the other supported path and needs its own credentials. If
the actual workflow files disagree with this description, trust them over
this document, and update this checklist to match.

The sequence below follows the [4.0.2 release](https://github.com/mssql-rust/mssql-rust/releases/tag/v4.0.2)
and its [trusted publishing run](https://github.com/mssql-rust/mssql-rust/actions/runs/48538034676).

## What the repo's own files establish

- `mssql/Cargo.toml`'s `[package] version` is the single source of truth for
  the published version — check the live file, don't trust a number written
  down here; it goes stale the moment a release lands.
- `mssql/CHANGELOG.md` accumulates entries under an `## Unreleased` heading
  (with `### Added` / `### Changed` / `### Fixed` / `### Security`
  subsections) as they land, per
  [`CONTRIBUTING.md`](../../mssql/CONTRIBUTING.md)'s "Update CHANGELOG.md
  for user-facing changes" instruction. Below `## Unreleased`, the file
  keeps a full history of dated `## Version X.Y.Z` sections going back
  through Tiberius's own changelog — that's the format a new release's
  section should match.
- The crate's version and its `CHANGELOG.md` entry are two separate facts
  that must agree — `spec/rust-msrv-n-minus-2/index.md`'s own "single source
  of truth" framing for `rust-version` is a useful model: don't let a
  version bump land without the corresponding changelog section, or vice
  versa.

## A sensible sequence, given that

1. **Confirm `Unreleased` is actually ready to ship.** Read it end to end —
   every entry should describe a real, landed, verified change (see
   [`verification-commands.md`](verification-commands.md) and
   [`pr-triage-checklist.md`](pr-triage-checklist.md)), not an
   in-progress or speculative one. An AI agent may make this call itself —
   see [`../../mssql/spec/ai-release-authorization/index.md`](../../mssql/spec/ai-release-authorization/index.md) —
   but only on verification it ran itself, this session; an earlier
   session's or a human's say-so isn't a substitute for re-running the
   matrix against the exact commit being released.
2. **Decide the version number** per semver, informed by what's actually in
   `Unreleased` — a breaking API change (this fork's changelog marks these
   `BREAKING:` in past entries) needs a major/minor bump per the crate's
   pre-1.0/post-1.0 status at the time; an additive feature or fix-only
   release does not.
3. **Turn `## Unreleased` into a dated version section**. Rename the
   heading to `## Version X.Y.Z` (matching the existing history's format)
   and start a fresh, empty `## Unreleased` above it for the next cycle.
4. **Bump `version` in `mssql/Cargo.toml`** and both `llms.json` files
   (`mssql/` and `mssql-rust.github.io/static/`). Commit the release.
   The crate ignores `Cargo.lock`. The site's package version is independent.
5. **Run the full [verification matrix](verification-commands.md)** on that
   exact commit, including build, library tests, formatting, Clippy,
   MSRV, security checks and live SQL Server tests with default features,
   `--features=all` and the relevant backend configurations. Run
   `cargo publish --dry-run` from `mssql/`. Push the commit and verify
   the Cargo tests workflow for the same SHA before publishing.
6. **Tag the verified commit** with an annotated tag, for example
   `git tag -a vX.Y.Z -m "mssql X.Y.Z" <sha>`. Push the tag to origin.
7. **Publish** with `gh workflow run publish.yml --ref vX.Y.Z`. The workflow
   refuses unless the Cargo tests push run on `main` succeeded for the tagged
   SHA. A push of several commits gets a run for its last one only, and a
   commit outside that workflow's path filters gets none. Check
   that the run uses the tagged SHA. Wait for both jobs and verify the
   version on crates.io.
8. **Publish the GitHub Release** for the existing tag with the title
   `mssql X.Y.Z` and the dated changelog entries. Export the updated
   site from main with `make github-pages` at the repository root.
