# Local testing and CI optimizations

Specification for fast, layered local verification (`bin/ci-local`), change classification (`bin/ci-changes`), `cargo-nextest` profiles (`mssql/.config/nextest.toml`), and 4-mirror `pre-push` hook deduplication (`.githooks/pre-push`).

The key words MUST, MUST NOT, SHOULD, SHOULD NOT, and MAY follow RFC 2119 and RFC 8174.

## Goals

- Keep everyday local iteration (`--smoke` and `--changed`) fast and free of live SQL Server dependencies.
- Never weaken compiler/lint/safety guards (`-D warnings`, `overflow-checks = true`, `retries = 0`, MSRV checks, or live SQL Server CI gates).
- Skip Rust/Cargo work completely (`rust=false`, zero Cargo invocations) when a change touches only documentation, specs, or the static site.
- Deduplicate `git push` verification across the `origin` push mirrors (GitHub, GitLab, Codefloe) using a git-dir stamp file.

## Requirements

- **OPT-1. Nextest profiles.** `mssql/.config/nextest.toml` MUST configure:
  - `[profile.default]` with `fail-fast = false`, `retries = 0`, and `slow-timeout = { period = "60s", terminate-after = 10 }`.
  - `[profile.ci]` with `retries = 0`, `fail-fast = false`, and `slow-timeout = { period = "60s", terminate-after = 10 }`.
  - `[profile.smoke]` with `fail-fast = true`, `retries = 0`, `status-level = "fail"`, `final-status-level = "slow"`, and `slow-timeout = { period = "60s", terminate-after = 10 }`.
  - `mssql/Cargo.toml` profiles (`[profile.dev] debug = "line-tables-only"`, `[profile.release] overflow-checks = true`, `[profile.mutants]`) MUST remain intact.
- **OPT-2. Change classification (`bin/ci-changes`).** `bin/ci-changes` MUST be an executable POSIX `sh` script supporting `--stdin`, `--base REF`, default working-tree + untracked inspection, and `--format=env|human`.
  - Root untracked `tasks.md` MUST be excluded by default unless tracked or explicitly named (`--include-tasks-md` or `--stdin`).
  - Changes MUST be classified into `rust` (`mssql/*` non-doc files, `rust-toolchain.toml`), `crates` (`mssql`, `runtimes-macro`, `rustls-provider`, `fuzz`), `docs`, `site`, `scripts`, and `ci`.
  - `mssql/Cargo.toml` MUST also count as `docs`, so a version bump runs `doc-checks`.
  - Docs-only and site-only changes MUST emit `rust=false` and trigger zero Cargo invocations.
  - A missing base or failed Git diff MUST stop classification with a nonzero exit.
- **OPT-3. Tiered local CI (`bin/ci-local`).** `bin/ci-local` MUST be an executable POSIX `sh` script supporting `--smoke` (default), `--changed [BASE]`, `--fast`, `--full`, `--list`, `--keep-going`, `--fail-fast`, `CARGO_NEXTEST=0`, and clean-room `kache`/wrapper sanitization unless `CI_KEEP_CACHE=1`.
  - `--smoke`: cheap-first fail-fast — `doc-checks` (relative Markdown link validation, `.local` hostname guard, size limits, the major version in `SECURITY.md` against `mssql/Cargo.toml`, shell syntax; it MUST fail without `python3`), `ci-local-tests` (`bin/test-ci-local`), `cargo fmt --check`, single-pass `cargo clippy --workspace --all-targets --features=all -- -D warnings`, and `cargo nextest run --profile smoke --lib` (fallback `cargo test --lib`), with no live SQL Server required.
  - `--fast`: adds the CI clippy feature matrix (`default`, `rustls-no-provider,tds73`, `all`, `--all-features`), `--lib` unit test matrix (`default`, `all`, `--no-default-features`), DB-free integration tests (`tls_trust_native`, `test_server_script`, `serde_tests`, `tls_local`, `tls_trust_native_system_roots`, and `tests/rustls-provider/Cargo.toml` across all provider features), DB-free doctests (or full doctests when live SQL Server env is configured), and `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --workspace --all-features`.
  - `--full`: adds `mssql-rust.github.io/` `npm run check && npm run build` (when `node_modules` and `npm` are present; otherwise `SKIP`) and the live SQL Server test + doctest suite when `MSSQL_TEST_URL` or `MSSQL_TEST_CONNECTION_STRING` is set (otherwise cleanly `SKIP`).
  - Each gate MUST fail if any command fails. `--keep-going` continues to later gates and MUST preserve the failing result.
  - Changed mode MUST check all affected workspaces, including the standalone fuzz and provider crates. A change to either pair of guidance files MUST trigger the size check.
- **OPT-4. Pre-push hook and mirror deduplication (`.githooks/pre-push`, `bin/install-hooks`).**
  - `bin/install-hooks` MUST configure `git config core.hooksPath .githooks`.
  - `.githooks/pre-push` MUST support `CI_PRE_PUSH_MODE=smoke|changed|fast|full|off` (default `smoke`), `CI_PRE_PUSH_NO_CACHE=1`, and `CI_PRE_PUSH_DRY_RUN=1`.
  - Deduplication MUST store the verified state fingerprint in `$(git rev-parse --git-dir)/ci-local-pre-push.stamp` so pushing the same commit to every `origin` mirror executes checks once and skips the other mirrors.
  - Fingerprinting MUST inspect tracked changes and relevant untracked files while ignoring untracked `tasks.md` so an untracked `tasks.md` never breaks or invalidates the hook.
  - In changed mode the fingerprint MUST include the required checks and crates so a narrower run cannot satisfy a wider one.
  - The fingerprint MUST include the live SQL Server settings, so a run that skipped the live suite cannot satisfy one with a server configured.
  - The gates test the working tree. A push of a commit other than `HEAD` MUST be refused.
- **OPT-5. Self-tests (`bin/test-ci-local`) and `Makefile`.**
  - `bin/test-ci-local` MUST verify `bin/ci-changes`, `bin/ci-local --list`, docs-only zero-Cargo skipping, and isolated temporary-repository 4-mirror `git push` stamp deduplication.
  - `Makefile` MUST expose `.PHONY` targets `smoke`, `test-changed`, `ci-fast`, `test-ci-local`, and `install-hooks`.

## Measured timings

Measured on macOS arm64 (`rustc 1.100.1`, `cargo-nextest 0.9.149`) inside `/Users/jph/git/mssql-rust/mssql-rust`.

### Baseline (before optimization)

| Command | Wall (`real`) | User | Sys | Notes |
| --- | ---: | ---: | ---: | --- |
| `cargo test --lib` (default, 584 tests) | 4.57s | 4.18s | 0.61s | Ambient `RUSTC_WRAPPER=kache`, warm target |
| `cargo test --lib --features=all` (635 tests) | 4.23s | 4.61s | 0.54s | Ambient `RUSTC_WRAPPER=kache` |
| `cargo clippy --features=all -- -D warnings` | 6.61s | 6.84s | 0.81s | Ambient `RUSTC_WRAPPER=kache` |
| `cargo clippy --workspace --all-targets --features=all -- -D warnings` | 3.67s | 5.98s | 2.46s | Ambient `RUSTC_WRAPPER=kache` |
| `cargo fmt --check` | 0.25s | 0.20s | 0.02s | Formatting check |
| Clean-room `cargo test --lib` (default, warm) | 0.68s | 0.15s | 0.20s | `kache` unset |
| Clean-room `cargo clippy --workspace --all-targets -- -D warnings` | 6.48s | 5.09s | 1.75s | `kache` unset |
| Clean-room `cargo nextest run --lib` (584 tests) | 0.97s | 2.70s | 2.00s | `kache` unset |

### After optimization (`bin/ci-local`)

| Command | Wall (`real`) | User | Sys | Notes |
| --- | ---: | ---: | ---: | --- |
| `bin/ci-local --smoke` | 4.25s | 4.27s | 3.22s | `doc-checks` (0s), `ci-local-tests` (3s), `rust-fmt` (0s), `rust-clippy-smoke` (0s), `rust-unit-smoke` (1s) |
| `CARGO_NEXTEST=0 bin/ci-local --smoke` | 3.65s | 1.62s | 1.46s | `cargo test --lib` fallback |
| `bin/ci-local --changed` (with Rust config edit) | 4.33s | 4.21s | 3.26s | Runs smoke Rust + doc/script gates |
| `bin/ci-local --changed` (docs/site-only) | <0.2s | — | — | `rust=false`, 0 Cargo invocations (verified in `bin/test-ci-local`) |
| `bin/ci-local --full` (no live SQL Server) | 35.02s | 40.70s | 16.47s | Full clippy/unit matrices, DB-free integration, DB-free doctests, `cargo doc`, `site-build`; `rust-live-db` cleanly skipped |

## Deferred to CI and live SQL Server matrix

Local `--smoke` and `--fast` never require a live SQL Server. The following remain deferred to `--full` (when `MSSQL_TEST_URL` or `MSSQL_TEST_CONNECTION_STRING` is set) and GitHub Actions (`.github/workflows/test.yml`, `.github/workflows/pr-code-security.yml`):

- **Live SQL Server integration matrix (`cargo-test-linux`, `cargo-test-windows`, `cargo-test-macos`):** SQL Server `2017`, `2019`, `2022`, `2025`, and `azure-sql-edge` across the TLS/date/auth feature matrix (and Windows SSPI / macOS Lima VZ legs).
- **Live-DB doctests:** 16 of 39 doctests connect to SQL Server (`localhost,1433` or `MSSQL_TEST_CONNECTION_STRING`); `--fast` runs the 23 DB-free doctests when offline and `--full`/CI runs all doctests when a server is configured.
- **MSRV toolchain verification (`msrv`):** `cargo check --all-targets --workspace` on the pinned N-2 toolchain (`1.99`, or locally via `make ci-minimum-supported-rust-version`).
- **Windows cross-target Clippy (`x86_64-pc-windows-msvc`):** Unix-only auth features checked on Windows target.
- **Supply-chain, security, and coverage gates:** `cargo-deny`, `gitleaks`, CodeQL, and `cargo-llvm-cov` (at least 99% line and function coverage against SQL Server 2022 and 2025 independently).
