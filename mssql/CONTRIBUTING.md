# Contributing to mssql

Thanks for considering a contribution. `mssql` is a fork of
[Tiberius](https://github.com/prisma/tiberius) focused on ongoing maintenance
and security updates — see the [README](README.md#fork-of-tiberius) for the
full story and the fork's goals. Contributions in that spirit are especially
welcome: dependency and CVE updates, support for current SQL Server and TDS
protocol versions, bug fixes, and small, well-scoped improvements.

## Before you start

- For anything more than a small fix, please open an issue first to discuss
  the approach. It saves rework on both sides.
- Security issues should **not** be filed as public issues — see
  [Security](README.md#security) in the README.
- By contributing, you agree your contribution is licensed under the same
  [MIT](LICENSE-MIT.txt), [Apache-2.0](LICENSE-APACHE.txt) and
  [CeCILL-B](LICENSE-CECILL-B.txt) licenses as the rest of the crate, at the
  recipient's option.

## Getting set up

You'll need:

- A recent stable Rust toolchain (this repo pins the current stable release via
  `rust-toolchain.toml`; see [MSRV](#msrv) below for the minimum it must
  compile on).
- Podman or Docker, to run a local SQL Server for integration tests.
- On Linux, the OpenSSL and Kerberos headers if you're touching
  `vendored-openssl` or `integrated-auth-gssapi`: `sudo apt install -y
  openssl libkrb5-dev` (see the [feature flags table](README.md#feature-flags)
  for what each flag needs).

Clone the repo and build:

```sh
git clone https://github.com/mssql-rust/mssql-rust.git
cd mssql-rust/mssql
cargo build
```

## Running the tests

Most tests are integration tests that need a live SQL Server. Start one with
Docker Compose (pick whichever version you want to test against):

```sh
DOCKER_BUILDKIT=1 docker compose up -d mssql-2022
```

Or with Podman (or Docker), using the script that waits until the server
accepts logins. `IMAGE` picks `docker/docker-$IMAGE.dockerfile`, for example
SQL Server 2025 on port 1435, beside a server already on 1433:

```sh
IMAGE=mssql-2025 NAME=mssql-test-2025 PORT=1435 ./docker/test-server.sh up
```

The SQL Server images are x86_64 only. On Apple silicon, turn on Rosetta in
the Podman machine (`podman machine init --rosetta`) or in Docker Desktop.
See [`spec/sql-server-2025-testing`](spec/sql-server-2025-testing/index.md).

Set the connection string the tests read (`.envrc` has a ready-to-use default
if you use [direnv](https://direnv.net/)):

```sh
export MSSQL_TEST_CONNECTION_STRING="server=tcp:localhost,1433;user=SA;password=<YourStrong@Passw0rd>;TrustServerCertificate=true"
```

Then run the tests:

```sh
cargo test --features=all
```

Unit tests that don't need a database (`cargo test --lib`) run without any of
the above.

### Feature flags

The crate supports several optional, often mutually-relevant feature
combinations — see the [feature flags table](README.md#feature-flags) for
what each one does. CI exercises this exact matrix, so if you're touching
TLS, date/time, or decimal handling, it's worth checking more than the
default build:

```sh
cargo test --features=all
cargo test --no-default-features
cargo test --no-default-features --features=jiff
cargo test --no-default-features --features=time
cargo test --no-default-features --features=rustls
cargo test --no-default-features --features=rustls-webpki-roots
cargo check --lib --no-default-features --features=rustls-no-provider,tds73
cargo test --no-default-features --features=vendored-openssl
```

### Benchmarks

Benchmarks use [criterion](https://crates.io/crates/criterion):

```sh
cargo bench --bench offline   # no server: connection-string parsing, row access, conversions
cargo bench --bench live      # needs MSSQL_TEST_CONNECTION_STRING; skipped otherwise
```

`live` measures connect + login, a `SELECT 1` round trip, a parameterized
query, streaming 10,000 rows, and bulk-inserting 10,000 rows. Results and
HTML reports go to `target/criterion/`. Compare runs on the same machine and
server; criterion reports the change against the previous run. Save a
baseline with `-- --save-baseline before` and compare with `-- --baseline before`.

### Coverage

Coverage uses [cargo-llvm-cov](https://crates.io/crates/cargo-llvm-cov)
(`cargo install cargo-llvm-cov`, plus `rustup component add llvm-tools-preview`),
so it runs on macOS as well as Linux:

```sh
sh scripts/llvm-cov.sh                           # offline: unit tests + tests/tls_local.rs
sh scripts/llvm-cov-live.sh                      # everything; needs MSSQL_TEST_CONNECTION_STRING
sh scripts/check-coverage.sh target/llvm-cov-live/lcov.info
```

Reports (HTML and `lcov.info`) go to `target/llvm-cov/` and
`target/llvm-cov-live/`. The scripts hold the feature set and the
excluded paths (`--ignore-filename-regex`). `target/` is among them, so the
`target/package/` copies left by `cargo publish` don't count as uncovered code.

CI runs the live suite on SQL Server 2022 and 2025. Each run gates
production lines and functions independently at 99% and uploads the HTML and
`lcov.info` as `coverage-report-2022` or `coverage-report-2025`.
See the [coverage spec](spec/test-coverage/index.md) for exclusions.

### Fuzzing

`fuzz/` holds [cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz) targets
(`cargo install cargo-fuzz`; needs a nightly toolchain). `token_stream`
feeds arbitrary bytes, framed as server response packets, through the token
decoder that reads every query, execute and login response:

```sh
cd fuzz
cargo +nightly fuzz run token_stream -- -max_total_time=300
```

A crash, hang or out-of-memory input is saved under `fuzz/artifacts/`;
`cargo +nightly fuzz run token_stream <file>` replays it. The targets call
`mssql::fuzz`, which the internal `fuzzing` feature enables; it is not
public API.

## Code style and checks

Before opening a PR, run what CI runs:

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --all-targets --features=all -- -D warnings
cargo clippy --workspace --all-targets --all-features -- -D warnings
```

`cargo fmt` (no `--check`) will fix formatting for you. Clippy warnings are
treated as errors in CI, so please fix or (rarely, with a comment explaining
why) `#[allow]` them rather than leaving them for review.

### MSRV

This repo's Minimum Supported Rust Version policy is documented in
[`spec/rust-msrv-n-minus-2/index.md`](spec/rust-msrv-n-minus-2/index.md):
current stable Rust minus two minor versions, recorded as `rust-version` in
`Cargo.toml`. CI's `msrv` job compiles the workspace on exactly that pinned
toolchain — if you use a language or standard-library feature newer than the
MSRV, that job will fail. Check locally with:

```sh
cargo +<msrv-version> check --all-targets --workspace
```

CI also compiles the features the default build leaves out, so repeat the
command with `--features=all`, with
`--no-default-features --features=rustls,tds73` and with
`--no-default-features --features=vendored-openssl,tds73`.

## Commits and pull requests

- Favor small, focused commits over large, sweeping ones — this mirrors the
  fork's own stated priorities and makes review and future bisecting easier.
- A short, imperative commit subject works well, optionally in the loose
  `type: subject` style already used in this repo's history (`fix:`,
  `feat:`, `chore:`, `style:`, `test:`, `ci:`, `docs:`, `refactor:`). Not a
  hard requirement, just a helpful convention.
- Update [`CHANGELOG.md`](CHANGELOG.md) for user-facing changes.
- Make sure the formatting and Clippy checks above and the relevant
  `cargo test` feature combinations pass before
  requesting review.
- CI runs clippy, rustfmt, the MSRV check, and the full test matrix (Linux,
  Windows, macOS) against several SQL Server versions on every PR.

## Using AI tools

Using an AI coding tool to help with a contribution is fine — this project
uses them heavily itself. Disclose it: say so in the commit/PR description,
and if the tool made the commit, let it add its own `Co-Authored-By:`
trailer — that's a disclosure convention, not a claim of authorship. The
git `author`/`committer` identity must still be a human — yours —
regardless of how much of the change a tool helped write. See
[`AI_STATEMENT.md`](../AI_STATEMENT.md) for the fuller statement.

## Reporting bugs

Please include: the `mssql` version, the feature flags in use, the SQL
Server version and platform you're targeting, and a minimal reproduction if
possible. If the issue involves a protocol-level detail, a packet capture or
reference to the [MS-TDS specification](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-tds/)
is very helpful.

## Thanks

Thanks again to the Tiberius maintainers and contributors whose work this
fork is built on, and to everyone who contributes here.
