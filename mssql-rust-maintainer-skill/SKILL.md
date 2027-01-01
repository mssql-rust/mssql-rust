---
name: mssql-rust-maintainer-skill
description: Maintain the mssql-rust monorepo (the `mssql` crate, a maintenance fork of Tiberius, plus its SvelteKit site) - triaging upstream Tiberius PRs and issues from tasks.md/issues.md/plan.md, the spec-driven rules, build/test/clippy/MSRV commands, live SQL Server testing with podman, release and publish via trusted publishing, and pitfalls. Use when fixing, reviewing, triaging or releasing this fork. For writing application code against the crate, see mssql-skill.
---

# mssql-rust-maintainer-skill - changing this repository

## Read first

Paths below are relative to the repo root. This skill is the task-oriented layer (checklists and commands); judgment calls are best learned from how `mssql/tasks.md` and `mssql/issues.md` already made them.

1. `AGENTS.md` (root). Spec-driven: read `spec/` before work; spec wins over other files. Then the one matching `agents/` guide: `pr-triage.md`, `release.md`, `rust.md`, `site.md`. `CLAUDE.md` points back to AGENTS.md.
2. Crate specs in `mssql/spec/`: `ai-release-authorization`, `bulk-insert-encoding`, `dependabot`, `public-enum-evolution`, `request-cancellation`, `rust-msrv-n-minus-2`, `sensitive-data-in-logs`, `sql-server-2025-testing`, `test-coverage`, `tls-trust-configuration`. Root `spec/`: `index.md`, `llms-json-and-llms-txt`, `monorepo-github-pages`, `node-current-version`, `post-quantum-cryptography`, `rust-checked-arithmetic`, `tests/optimizations`.
3. `mssql/plan.md` (ordered releases), `mssql/tasks.md` (upstream PR triage), `mssql/issues.md` (upstream issue triage), `mssql/CHANGELOG.md` "Unreleased". Read whole entries; they show the expected reasoning.
4. `AI_STATEMENT.md`, `CONTRIBUTING.md`, `mssql/CONTRIBUTING.md`.

## Layout

Two independent subprojects in one repo: `mssql/` (the crate; its own Cargo workspace with `runtimes-macro`, edition 2021, `rust-version` 1.99, benches, `docker/`, `scripts/`, `tests/`, `examples/`) and `mssql-rust.github.io/` (SvelteKit site, npm; has its own version unrelated to the crate). Root `Makefile` + `bin/`: `github-pages`, `ci-minimum-supported-rust-version`, `test-benchmarks`, `test-coverage`, `smoke`, `test-changed`, `ci-fast`, `test-ci-local`, `install-hooks` (`bin/ci-local`). CI in `.github/workflows/`: `test.yml`, `pr-code-security.yml` (Gitleaks, CodeQL), `publish.yml`. Work often happens on a release branch (e.g. `release/4.0`) and triage branches (`upstream/*`); do not switch branches you did not start.

## Commands (run from `mssql/`)

```sh
cargo build && cargo test --lib                  # no server needed
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings      # also with --features=all and --all-features
cargo +1.99 check --all-targets --workspace      # MSRV (read the pin from Cargo.toml)
cargo deny check ; cargo audit                   # exceptions in .cargo/audit.toml, dated
cargo bench --bench offline                      # criterion; `live` bench needs a server
sh scripts/llvm-cov.sh ; sh scripts/llvm-cov-live.sh   # coverage
```

Live tests (protocol, bulk insert, auth, TLS changes need them):

```sh
./docker/test-server.sh up        # podman or docker, default azure-sql-edge (arm64 and x86_64)
export MSSQL_TEST_CONNECTION_STRING='server=tcp:localhost,1433;user=SA;password=<YourStrong@Passw0rd>;TrustServerCertificate=true'
cargo test
./docker/test-server.sh down
IMAGE=mssql-2025 NAME=mssql-test-2025 PORT=1435 ./docker/test-server.sh up   # full 2017..2025 images are x86_64 only
```

On Apple silicon the full images need Rosetta in the Podman machine (`podman machine init --rosetta`); they crash under QEMU. See `mssql/spec/sql-server-2025-testing`. Set `MSSQL_TEST_CONNECTION_STRING` explicitly. Many tests default to localhost:1433. The Strict login test requires `MSSQL_TEST_STRICT_CONNECTION_STRING`. CI runs a feature matrix: `--features=all`, `--no-default-features` with each of `jiff`, `time`, `rustls`, `rustls-webpki-roots`, `vendored-openssl`; `serde` tests need `--features serde` or `all`. Touching Config parsing or TLS selection: run one leg per TLS backend.

## Discipline

1. Read the whole upstream diff, not the title. Reject/hold anything with unpinned git dependencies, silent default flips, SQL built by string interpolation.
2. Security and supply-chain first, then correctness, then features; small focused commits, cherry-pick the good hunk of mixed PRs, consolidate PRs fixing the same cause.
3. Verify wire-protocol and bulk-insert changes live against real SQL Server (past protocol bugs were found only live).
4. Say what you did not verify, and why. Tiers in tasks.md: Reject / Build now / Build with modifications / Defer / superseded.
5. Keep server message text and credentials out of logs (`sensitive-data-in-logs`); new public enums get `#[non_exhaustive]` (`public-enum-evolution`); never put secrets in files (`.gitleaks.toml` is configured).
6. Check items off in both `plan.md` and the source file (`tasks.md`/`issues.md`) when they land; add CHANGELOG `## Unreleased` entries (`Added`/`Changed`/`Fixed`/`Security`; mark breaking ones).

## Release

Version lives in `mssql/Cargo.toml` (single source of truth; releases tagged `vX.Y.Z`, e.g. `v4.0.2`). Steps: confirm `Unreleased` is ready and verified this session; run the full matrix on the exact commit; choose semver (breaking changes need a major); rename `## Unreleased` to `## Version X.Y.Z` and start a fresh empty one; bump `version`; commit and push, and check that the tests passed for that SHA; create the annotated tag and push the tag; only then dispatch the publish workflow from it with `gh workflow run publish.yml --ref vX.Y.Z` (`.github/workflows/publish.yml` is workflow_dispatch only, rejects any ref but this version's tag, runs a dry-run first and uses crates.io trusted publishing via OIDC). `mssql/spec/ai-release-authorization` says an agent may judge a release ready and publish it, but only on verification it ran itself. Release checklist detail lives at [`references/release-checklist.md`](references/release-checklist.md). The site is deployed separately via `make github-pages` (pushes the monorepo, then splits the site to the pages repo).

## Pitfalls

- Never use Docker Desktop or Ollama in this project's workflow; prefer podman.
- For offline tests run `cargo test --lib`. A plain `cargo test` may attempt live logins even without a connection string.
- `async-std` support was removed (use smol); `chrono` feature was removed (use `jiff` or `time`).

## Checklists

| Your task | Use |
| --- | --- |
| Triaging the next upstream Tiberius PR or issue | [`references/pr-triage-checklist.md`](references/pr-triage-checklist.md) |
| Verifying a claim before writing it down ("this works", "fixes #NNN") | [`references/verification-commands.md`](references/verification-commands.md) |
| Preparing a release (version bump, CHANGELOG, tag) | [`references/release-checklist.md`](references/release-checklist.md) |
| Security reports | [`SECURITY.md`](../SECURITY.md), [`mssql/CONTRIBUTING.md`](../mssql/CONTRIBUTING.md) "Before you start", and [`mssql/README.md`](../mssql/README.md#security) |

## Scope discipline

Triage ends with a landed, tested, live-verified commit, or an explicit recorded reason it was rejected or deferred. State the intended outcome first; if new information changes it (a "small fix" needs real design work), say so and re-tier it rather than quietly finishing a smaller version.
