# Working in this repository

Operational guidance for contributors, human and agent. This file says **how
to work**; [`spec/`](spec/index.md) says **what must be true**. When they
seem to conflict, the spec wins and this file is wrong — fix this file.

Read this file first, then the one topic file in [`agents/`](agents/) that
covers what you are about to touch.

## Specification Driven Development

**The `spec/` directory is the source of truth.** 
- Before doing anything read all files inside the `spec/` directory using your file-reading tools.
- Treat all files inside `spec/` as strict requirements. Where any file disagrees with the spec, the spec wins: fix the file, or change the spec on purpose and bring the other files into line in the same commit. 
- Do not improvise structure, style, or citation practice.

## What this is

A two-subproject monorepo, each with its own git history preserved (merged in
via `git filter-repo`, not `git subtree`):

| Subproject | Directory | What it is |
| --- | --- | --- |
| The crate | [`mssql/`](mssql/) | A Rust TDS client for Microsoft SQL Server — a maintenance-focused fork of [Tiberius](https://github.com/prisma/tiberius) |
| The site | [`mssql-rust.github.io/`](mssql-rust.github.io/) | Its SvelteKit docs/landing site, deployed to GitHub Pages |

They are independent builds (`mssql/` is `cargo`, the site is `npm`) that
happen to live in one repo for convenience. A change to one only rarely needs
a change to the other — see [`agents/site.md`](agents/site.md) for the cases
that do (a new feature worth a landing-page mention, a crate-level
`llms.json`/`llms.txt` change that the site's copy should mirror in
site-appropriate form — see [`spec/llms-json-and-llms-txt/index.md`](spec/llms-json-and-llms-txt/index.md)).

## Topic guides

| Guide | Read it when you are |
| --- | --- |
| [rust.md](agents/rust.md) | editing any `mssql/src/**/*.rs`, its `Cargo.toml`, or its tests/examples |
| [pr-triage.md](agents/pr-triage.md) | triaging an upstream Tiberius PR or issue, or picking the next thing to build |
| [release.md](agents/release.md) | bumping the crate version or touching `CHANGELOG.md` |
| [site.md](agents/site.md) | editing anything under `mssql-rust.github.io/` |

## The fork, in one paragraph

`mssql` is a fork of Tiberius created to prioritize ongoing maintenance and
security updates ahead of current MSSQL/TDS versions, via small, focused
commits rather than large rewrites. Every fork-facing surface (crate-level
`README.md`, `src/lib.rs`'s top doc comment, `LICENSE-*.txt`) thanks the
Tiberius team and states this plainly. The license is MIT OR Apache-2.0 (as
upstream) OR CECILL-B (added 2026-12-09 by the maintainer) — never remove
the upstream MIT/Apache-2.0 options or change the license without the
maintainer asking. This applies to `mssql/` only;
the site has no upstream to credit.

## Where "what to build next" comes from

This project does not track work as freeform tickets. Two documents, both in
`mssql/`, are the actual work queues, each covering a different upstream
source:

- **[`tasks.md`](mssql/tasks.md)** — triage of upstream Tiberius **pull
  requests**. Sectioned Reject / Build now / Build with modifications /
  Defer / Already superseded, with a suggested build order at the bottom.
- **[`issues.md`](mssql/issues.md)** — triage of upstream Tiberius **issues**,
  same discipline, security-first.

A third file, **[`plan.md`](mssql/plan.md)**, orders the open items from
both into releases (3.x minor, 4.0 breaking window, waiting on a condition).
Read it to pick the next item. Read `tasks.md`/`issues.md` for each item's
evidence.

All three are living documents: check an item off `[x]` with a one-line "Done:
`<commit>`" note when it lands; don't delete finished entries (they're the
record of what was actually verified, and how). See
[`agents/pr-triage.md`](agents/pr-triage.md) for the full discipline before
triaging something new.

## Verification discipline

State what you verified and how, in the commit message — "verified live
against a container" and "verified by inspection, no live server available
here" are both fine; silence about which one happened is not. See
[`agents/rust.md`](agents/rust.md) for the actual commands
(`cargo test`/`clippy`/`docker/test-server.sh`).

For fast, tiered local CI checks without a live SQL Server (per
[`spec/tests/optimizations/index.md`](spec/tests/optimizations/index.md)):

- `make smoke` (`bin/ci-local --smoke`) — cheap-first fail-fast doc/link/script
  checks, `bin/test-ci-local`, `cargo fmt --check`, single-pass Clippy `-D warnings`,
  and `cargo nextest run --profile smoke --lib`.
- `make test-changed` (`bin/ci-local --changed`) — classifies changes via
  `bin/ci-changes` and skips Cargo entirely (`rust=false`) for docs/site-only edits.
- `make ci-fast` (`bin/ci-local --fast`) — full feature-matrix Clippy/tests,
  DB-free integration tests, DB-free doctests, and `cargo doc --no-deps`.
- `bin/ci-local --full` — adds site check/build (`mssql-rust.github.io/`) and the
  live SQL Server suite when `MSSQL_TEST_URL`/`MSSQL_TEST_CONNECTION_STRING` is set.
- `make install-hooks` (`bin/install-hooks`) — enables `.githooks/pre-push` with
  mirror stamp deduplication (`CI_PRE_PUSH_MODE=smoke|changed|fast|full|off`).

## Release authorization

An AI agent may decide a specific release of the `mssql` crate is ready and
publish it — not only prepare one for a human to publish. See
[`mssql/spec/ai-release-authorization/index.md`](mssql/spec/ai-release-authorization/index.md)
for the actual rule and the readiness gate it's conditioned on, and
[`agents/release.md`](agents/release.md) for the mechanics.

## AI-agent skills

Two skill folders at the monorepo root give a task-scoped agent (this
session or another) a faster on-ramp than reading everything above:

- [`mssql-skill/`](mssql-skill/) — using the crate: concepts, feature flags,
  which example to reach for.
- [`mssql-rust-maintainer-skill/`](mssql-rust-maintainer-skill/) — maintaining
  the fork: PR/issue triage, verification commands, release steps.

Load the one that matches the task; this file and the `agents/` guides are
still the source of truth if a skill and this file ever disagree.

## What not to do without asking

- Don't force-push to any of the `origin` remotes (GitHub/GitLab/Codefloe,
  all `mssql-rust/mssql-rust`) or to the `github-pages` remote
  (`mssql-rust/mssql-rust.github.io`) — a plain push is routine (feature
  branches, tags), but a force-push can silently roll back history or, for
  `github-pages`, the live site; if a plain push is rejected as non-fast-forward,
  that's the safety mechanism working, not something to override without
  understanding why.
- Don't bump a dependency's version, or the crate's own version, as a side
  effect of an unrelated change.
- Don't change the license unasked, remove the Tiberius attribution, or change the MSRV
  policy's rule (raising the tracked *value* to follow the rule is routine
  and does not need to ask — see [`spec/`](mssql/spec/rust-msrv-n-minus-2/index.md)).
