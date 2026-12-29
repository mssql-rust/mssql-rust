# Session Tasks & Backlog Handoff

## Review and backlog, 2026-12-29

- [x] **#275, output parameter names.** Done in `d23717d`. SQL Server
  returned 12 for `@n` and 34 for `@@n`, but both lookups yielded 12.
  Verified distinct results live and both token orders offline.
- [x] **#275, output parameter capacity.** Done in `e64afee`. Reproduced
  text and binary truncation, loss of fractional seconds and decimal
  conversion error 8114. SQL Server 2022 (16.0.4335.5) passed 15 procedure
  tests with default features and 14 with only `rustls`. Input-only
  parameters retain their wire format.
- [x] **COV-3, legacy text decoding.** Done in `dae2311`. Checked the
  missing-collation error and the different meanings of the same bytes
  in `text` and `ntext`. Clean SQL Server 2022 coverage passed with
  8,888/8,970 production lines (99.09%) and 1,203/1,212 functions
  (99.26%). Both the baseline and final LLVM reports named only Tokio's
  `start_index` in the profile warning. SQL Server 2025 was not rerun.
- [x] **Verification at `dae2311`.** The default run passed 657 library
  and 389 integration tests. The `--features all` run passed 709 library
  and 515 integration tests. Each passed 38 doctests and skipped nine
  integration tests and one doctest. Without default features 602 library
  tests passed. All three Clippy configurations, Rust 1.99, arithmetic
  checks and `make smoke` passed.

## Review and backlog, 2026-12-28

- [x] **Legacy LOB and UTF-16 reads.** Done in `742132c` and `d4b19eb`.
  Reproduced an oversized `text` read and a raw copy of three `nchar`
  bytes. Verified an emoji split across four chunks offline and copied
  32,768 supplementary characters followed by empty and nonempty rows
  in both UTF-16 and UTF-8 on SQL Server 2022 (16.0.4335.5).
- [x] **Decimal and numeric widths.** Done in `5b603eb`. Rejected
  inconsistent column sizes and value lengths before reading the sign.
  Both Tokio and smol passed the live precision boundary tests.
- [x] **Decoder verification at `d4b19eb`.** The default SQL Server 2022
  run passed 653 library and 384 integration tests. The `--features all`
  run passed 705 library and 510 integration tests. Each passed 38
  doctests and skipped nine integration tests and one doctest. Without
  default features 598 library tests passed. All three Clippy configurations
  and Rust 1.99 passed.
- [x] **RCA-IN-6, received lengths.** Done in `e214a45` and `49da07c`.
  Reproduced oversized `sql_variant` values and inconsistent scalar
  metadata. Checked invalid headers without supplying payload bytes.
- [x] **Nullable `smalldatetime`.** Done in `ae0c7d9`. Reproduced the
  typed null mismatch between ROW and NBCROW. Verified both widths
  with Tokio and smol on SQL Server 2022 (16.0.4335.5).
- [x] **Decoder verification at `49da07c`.** SQL Server 2022 passed
  648 library and 381 integration tests by default, and 700 library
  and 507 integration tests with `--features all`. Both runs passed
  38 doctests and skipped nine integration tests and one doctest.
  Without default features 593 library tests passed. All three Clippy
  configurations and Rust 1.99 passed.
- [x] **BULK-7, SQL Server 2025 types.** Done in `64dd853`. Verified
  large JSON documents, maximum-width vectors and native dimension
  errors on SQL Server 2025 CU11 (17.0.5065.9, Windows).
- [x] **BULK-11, large objects.** Done in `94a0017`. Reproduced errors
  4816 and 515 on SQL Server 2022 (16.0.4335.5). Verified XML, text,
  ntext and image readback, including empty and null values, a Cyrillic
  collation and a marker column after the large objects.
- [x] **Large-object and native-type verification.** SQL Server 2022
  passed 643 library and 377 integration tests by default. The
  `--features all` run passed 695 library and 502 integration tests
  before the extra null and XML RPC cases. Both passed 38 doctests.
  The library passed 588 tests without default features. SQL Server
  2025 CU11 passed 26 targeted integration tests at `64dd853`, including
  all eight native-type tests. All three Clippy configurations and
  Rust 1.99 passed.
- [x] **BULK-7, integer and date/time limits.** Done in `3431bb6`.
  Verified both nullabilities on SQL Server 2022 (16.0.4335.5) and
  SQL Server 2025 CU11 (17.0.5065.9). Rejected impossible raw values
  and matched the server's rounding into 1753.
- [x] **SS25-6, readiness.** Done in `fa2d276`. A fresh SQL Server 2022
  refused the test login after reporting readiness. Verified the query
  check with Podman and simulated a retry in all three CI wait loops.
- [x] **BULK-7, money inputs.** Done in `9787d82`. Verified exact scaled
  counts and legacy floating-point bindings on SQL Server 2022.
- [x] **BULK-7, text, binary, bit and GUIDs.** Done in `9f6361d`.
  Verified bounded and MAX lengths, padding, both bit values and GUID
  byte order on SQL Server 2022.
- [x] **BULK-10, vectors in `sql_variant`.** Done in `6c703bd`.
  Reproduced the silent NULL in the encoder. Verified rejection and
  subsequent readback on SQL Server 2022 through both write paths.
- [x] **Decimal precision.** Done in `18e0798`. The fork already handled
  the scale-38 RPC in upstream #484. Reproduced and fixed a separate
  readback problem with oversized coefficients in columns and `sql_variant`.
- [x] **C-7 follow-up.** Done in `7b507e2`. Reject oversized short and
  PLP headers before attempting to read data. Verified the previous
  unexpected EOF with a header-only test.
- [x] **BULK-7 progress.** Done in `995c729` and `37d486e`. The
  [boundary tests](mssql/spec/bulk-insert-encoding/index.md) passed on SQL
  Server 2022 (16.0.4335.5) and SQL Server 2025 CU11 (17.0.5065.9).
  The [plan](mssql/plan.md#after-500) records the subsequent additions.
- [x] **Podman cleanup.** Done in `aecc896`. Verified creation, reuse
  and removal on Podman, plus failed startups and collisions using the
  recording engine. The [disk guidance](agents/podman-disk-space/index.md)
  is available. The separate containerization spec remains absent.
- [x] **Local checks.** Through `9f6361d`, SQL Server 2022 passed 639
  library and 373 integration tests by default, 691 library and 499
  integration tests with `--features all`, and 38 doctests in each
  configuration (eight integration tests and one doctest ignored).
  After `6c703bd` the 12 variant unit tests, all 13 bulk and TVP
  boundary tests on SQL Server 2022 and default Clippy passed.
  SQL Server 2025 CU11 passed targeted numeric and long-value tests, all
  seven native-type cases, the Strict login test and the seven boundary
  tests present at `3431bb6`. Formatting, ShellCheck,
  three Clippy configurations and Rust 1.99 passed.
- [ ] **External conditions.** Codefloe still defaults to the triage
  branch. Codeberg still reports the repository missing. No mirror or
  repository settings changed. Kerberos and Entra ID still need the
  environments in [the plan](mssql/plan.md#environment-gaps-that-block-verification).

## Handoff, 2026-12-27

[mssql 5.0.0](https://crates.io/crates/mssql/5.0.0) is published.
The [release notes](https://github.com/mssql-rust/mssql-rust/releases/tag/v5.0.0)
include the migration from integer `From` to checked `TryFrom`.
The [trusted publishing run](https://github.com/mssql-rust/mssql-rust/actions/runs/52040366919)
used annotated tag `v5.0.0` at `8d438d0`. The registry checksum matched
the downloaded archive and its Git metadata matched the tag on GitHub,
GitLab and Codefloe. There are no Homebrew or WinGet packages in this repo.

The [Pages deployment](https://github.com/mssql-rust/mssql-rust.github.io/actions/runs/52040799718)
published `2772900`. Verified the exported Git tree, [homepage](https://mssql-rust.github.io/)
and byte-for-byte equality of the deployed `llms.json` with the 5.0.0 site copy.

### Verification for 5.0.0

- [x] All 47 [Cargo jobs](https://github.com/mssql-rust/mssql-rust/actions/runs/52037922302)
  passed on `8d438d0` with all 23 December 26 audit fixes.
  The [migration guide](mssql/CHANGELOG.md#version-500) covers
  checked integer conversions, integrated authentication, BigDecimal and SSPI.
- [x] Verified 630 library and 358 integration tests with default features,
  then 682 library and 484 integration tests with `--features all` on SQL
  Server 2022. Both runs passed 38 doctests with one ignored. All five live
  benchmark checks and the 231-file publishing dry run passed.
- [x] The [SQL Server 2025 job](https://github.com/mssql-rust/mssql-rust/actions/runs/52037922302/job/160899631741)
  passed the seven native type tests and encrypted TDS 8.0 login. These
  eight cases are explicitly ignored in ordinary runs. The
  [Windows job](https://github.com/mssql-rust/mssql-rust/actions/runs/52037922302/job/160899631935)
  ran both named-instance tests. Hosted coverage passed on 2022 and 2025
  with 99.07% and 99.09% of production lines and 99.25% of functions.
  Both LLVM warnings named Tokio mpsc block helpers `start_index` and `offset`.
- [x] [Code Security](https://github.com/mssql-rust/mssql-rust/actions/runs/52037922314)
  passed. Merged [Dependabot PR 45](https://github.com/mssql-rust/mssql-rust/pull/45)
  in `aca99ca`. Verified Cargo audit and deny without the RSA exception
  (`0673a96`), npm and pnpm audits, the Node 26 build and Linux Nix shell
  evaluation. Both Dependabot update runs passed.
- [x] Pruned merged references on GitHub, GitLab and Codefloe. Codefloe
  still uses `upstream/triage-2026-11-29` as its default branch. No unused
  local branches or worktrees remain.

### Remaining work

- [x] Review repository alert settings. Rechecked 2026-12-28. Automated
  security fixes are enabled and unpaused on the monorepo. Both alert
  lists remain inaccessible. The Dependabot alerts API reported
  disabled alerts for the monorepo and Pages, so an empty alert list could
  not be verified. No open dependency PRs or issues remained at review.
- [ ] Recheck RustSec RUSTSEC-2026-0441 when SSPI or async-dnssd updates.
  SSPI 0.24 still pulls in unmaintained `pin-utils` through async-dnssd.
  On 2026-12-28 the registry still listed SSPI 0.24.0 and async-dnssd
  0.5.1. Confirmed the path with `cargo tree` and the warning with
  `cargo audit --no-fetch`.
- [x] Check the local Windows test VM's SSH service before another local
  2025 run. On 2026-12-28 SSH was running, but MSSQLSERVER was stopped.
  Started the service, verified CU11 through a temporary loopback tunnel,
  then closed the tunnel and shut down the VM.
  On 2026-12-27 the guest booted, but the SSH tunnel could not be
  established. SQL Server 2025 verification used hosted x86-64 CI. The guest shut
  down cleanly and the temporary 2022 container was removed.
- [ ] If moving Codefloe's default to `main`, retire its merged triage
  branch afterwards. Codeberg remains unreachable over SSH and is outside
  the three configured push destinations.
- [ ] Follow [the release plan](mssql/plan.md) for the separate Kerberos,
  domain and Entra ID work that needs provisioned infrastructure. The
  previously requested Podman specification has not been supplied.

Earlier entries below record the results and backlog as of their dates.

## Review follow-up, 2026-12-27

Six of 35 commits on main from December 13–26 credited Claude. The six P0
causes below predate those changes. See [the December 26 audit](docs/audits/2026-12-26.md)
for reproduction steps and the original severity ratings.

### Claude-assisted changes

- [x] **Conformance claims.** Rechecked cancellation and rounding from `8acf662`.
  Done in `7eb949b` and `bc7e030`. Both specs now record the counterexamples
  and distinguish scripted tests from SQL Server 2022 readback.
- [x] **Zero-copy test.** Done in `f0375bd`. The borrowed variant and pointer
  identity assertions passed. Intentional clones failed in a separate source copy.
- [x] **CI failure.** The no-TLS drain test broke the warnings-as-errors build.
  Done in `956ec69` before tagging 4.2.0. Cargo tests run 51259755781 passed.
- [x] **Coverage accounting.** `3d6656d` counted three indented test helpers.
  Done in `b3dcebc`. A five-function fixture now counts only two production methods.
- [x] **Keyword drift.** Done in `34bd0df`. The parser and count-only
  warning share their ADO aliases. The warning never prints keyword names or values.
- [x] **Review scope.** `8acf662` combined 2,178 insertions across 35 files,
  making independent review and rollback difficult. Split this P0 work into
  five implementation commits by concern, listed below. Keep future fixes focused.

### December 26 audit P0

The [5.0 migration notes](mssql/CHANGELOG.md#version-500) landed in `e055b26`.
All five smoke gates passed. With `--features all` and SQL Server 2022,
672 unit tests, 483 integration tests and 38 doctests passed. Eight Strict
and SQL Server 2025 cases were filtered out and one doctest was ignored.
Coverage reported 99.12% of lines and 99.33% of functions. LLVM flagged
two functions with mismatched data (C-23).

- [x] C-1. Reject reuse of an interrupted bulk handle. Done in `7eb949b`.
  Neither send nor finalize wrote another byte after a partial packet.
- [x] C-2. Prevent spurious Attention after local encoding errors. Done in
  `7eb949b`. Verified zero bytes on drain and successful live follow-up queries.
- [x] C-3. Round time and jiff inputs once. Done in `bc7e030`. Verified
  scales 6 and 7 with bulk and TVP readback on SQL Server 2022.
- [x] C-4. Reject unavailable integrated authentication. Done in `4f76c86`.
  Tested Unix backend combinations and live SQL login. Windows and domain
  authentication remain unverified.
- [x] C-5. Bind test databases to loopback. Done in `89debc2`. Checked five
  Compose mappings and the live Podman binding.
- [x] C-6. Replace integer From with checked TryFrom for 5.0 and round the
  full decimal once for f64. Done in `8f21e5b`. Tested fractions, unsigned
  negatives, exact scaled values, limits and float ties.

### December 26 audit P1

- [x] C-7. Validate declared blob lengths against chunk totals. Done in `2f0e5cb`.
- [x] C-8. Omit cell data and money amounts from bulk diagnostics. Done in `924a10a`.
- [x] C-9. Reject nonfinite JSON floats without converting them to NULL. Done in `f524bfb`.
- [x] C-10. Validate local datetimeoffset bounds in RPC, serde and decoding. Done in `0080e2a`.
- [x] C-11. Reject invalid routing intent and port zero. Done in `34bd0df`.
- [x] C-12. Report which Strict, native type and Browser tests actually ran. Done in `3337392`.
- [x] C-13. Preserve renamed and unusual Rust paths in changed-only CI. Done in `8faaaa6`.
- [x] C-14. Pass the live target through the minimum-Rust runner. Done in `8faaaa6`.
- [x] C-15. Fix the two arithmetic violations and require the scan in CI. Done in `6426914`.

### December 26 audit P2

- [x] C-16. Drain results while retaining only the requested rows. Done in `369eaf0`.
- [x] C-17. Propagate unexpected OpenSSL root store errors. Done in `e8fa4c7`.
- [x] C-18. Correct the vendored OpenSSL ALPN comment. Done in `ee49500`.
- [x] C-19. Track the negotiated group and check the dependency inventory in CI. Done in `6426914` and `9e6a405`.
- [x] C-20. Verify returned rows and values in live benchmarks. Done in `4d49cc4`.
- [x] C-21. Update the site README to require Node 26. Done in `f634246`.
- [x] C-22. Correct decimal precision and typed money NULLs in both llms.json files. Done in `f634246`.
- [x] C-23. Identify both Tokio functions behind the local LLVM warnings. Done in `3337392`.

## Session complete, 2026-12-26

**`mssql 4.3.1` is published to crates.io, tagged `v4.3.1`, released on GitHub, and `mssql-rust.github.io` is deployed.**
This handoff was originally local.

- [x] **Recent releases shipped:** `4.2.0` (`956ec69`, Dec 23) and `4.3.0` (`164eec3`, Dec 25; `publish.yml` run `517944...`) are live on crates.io.
- [x] **Cleanup completed:** deleted `mssql/fuzz/target` (~618 MiB) and 6 merged local branches (`maintenance/complete-2026-11-20`, `release/4.0`, `upstream/tiberius-0.13-backlog`, `upstream/tiberius-0.13-decisions`, `upstream/tiberius-0.13-sync`, `upstream/triage-2026-11-29`).
- [x] **`104b771`:** bumped `uuid` 1.30, `tokio` 1.55, `jiff` 1.1.1, `rustls_` 0.23.49, `openssl` 0.10.83, `indoc` 2.0.9; dropped obsolete `syn2` from `mssql/runtimes-macro/Cargo.toml`; pinned both `rust-toolchain.toml` files to `1.101.0` and `mssql-rust.github.io/.tool-versions` to `node 26.15.1`.
- [x] **`4ce0e50`:** preferred `rustup` over Homebrew Rust in `bin/ci-local`, `bin/make-ci-minimum-supported-rust-version`, and `mssql/scripts/llvm-cov-prepare.sh`; added offline unit/DB-free integration mode to `make-ci-minimum-supported-rust-version` (+ tests in `bin/test-ci-local`); fixed Rust `1.101.0` Clippy `redundant_field_names` (`pin_project_lite`) and `unnecessary_box_pin` in `mssql/src/sql_read_bytes.rs`; added `fuzz` job to `.github/workflows/pr-code-security.yml`.
- [x] **`A-7` closed:** `Cargo tests` run `51933362728` on `4ce0e50` passed both 99%+ production coverage gates independently (`coverage (2022)`: 8,692/8,770 = 99.11% lines, 1,182/1,190 = 99.33% functions; `coverage (2025)`: 8,693/8,770 = 99.12% lines, 1,182/1,190 = 99.33% functions).
- [x] **Fixed `Code Security` `fuzz` job target (`876c91a`):** passed `--target x86_64-unknown-linux-gnu` in `.github/workflows/pr-code-security.yml`; verified green in [`Code Security` run `51945012820`](https://github.com/mssql-rust/mssql-rust/actions/runs/51945012820).
- [x] **Released `4.3.1` (`876c91a737eb9318a27c4a4b34c68ba24c84bc30`, `v4.3.1`):** verified full offline + live SQL Server 2022 (`16.0.4335.5`) matrix locally (`bin/ci-local --full` 10/10, MSRV 1.99 / N-1 1.100, `cargo deny`, `cargo audit`, `cargo publish --dry-run` 224 files); pushed `main` and `v4.3.1` to GitHub, GitLab, and Codefloe; exported website `d5398e9c7c9e4c46717d4a818aec6d86d210753f` ([`Deploy to GitHub Pages` run `51945079148`](https://github.com/mssql-rust/mssql-rust.github.io/actions/runs/51945079148) succeeded); Hosted [`Cargo tests` run `51945012882`](https://github.com/mssql-rust/mssql-rust/actions/runs/51945012882) (47/47) and [`Code Security` run `51945012820`](https://github.com/mssql-rust/mssql-rust/actions/runs/51945012820) passed green; [`publish.yml` run `51959527993`](https://github.com/mssql-rust/mssql-rust/actions/runs/51959527993) succeeded (`mssql 4.3.1` live on crates.io); created GitHub Release [`v4.3.1`](https://github.com/mssql-rust/mssql-rust/releases/tag/v4.3.1).

### Work identified on December 26

- [ ] **`./spec/containerization-with-podman/index.md`:** file is not present in `spec/` or `mssql/spec/` yet; add and implement once provided.
- [x] Live Strict CI on SQL Server 2025. Done in `3337392`.
- [x] Retain unknown ADO.NET keywords with a count-only warning. Done in `34bd0df`.
- [x] Upgrade SSPI and BigDecimal for 5.0. Done in `d0139f7`.
- [ ] **Environment-gated Kerberos & Entra ID verification (`mssql/plan.md`):** Unix Kerberos empty SSPI reply (`A-11`), `#458` `Config::service_principal_name` live KDC verification, `#483` caller-supplied Kerberos token (needs KDC + domain-joined SQL Server), and live Entra ID + `UTF8_SUPPORT`.
- [ ] **Codeberg mirror (`git@codeberg.org:mssql-rust/mssql-rust.git`):** repository still missing/unreachable; re-add pushurl once created.

---

## Session complete, 2026-12-21

**`mssql 4.1.0` is published to crates.io, tagged `v4.1.0`, released on GitHub, and `mssql-rust.github.io` is deployed.**
This handoff was originally local.

- [x] **Audit directories checked**: `docs/audits/` and `audits/` are both empty (`0` files).
- [x] **Not applicable (verified absent)**: no `CC-BY-NC-SA-4.0` license (`mssql` is `MIT OR Apache-2.0 OR CECILL-B`; `CODE_OF_CONDUCT.md` is `CC BY-SA 4.0`), no PostgreSQL, no `mimalloc`/`chrono`/`ring`/`cron`/`tarpaulin` (`ring` banned in `mssql/deny.toml`, coverage on `cargo-llvm-cov`), no search index to split. Rust `1.100.1` pinned (`MSRV 1.98`), integration tests folded into `tests/main.rs`, Cargo profiles and `Makefile`/`bin/` scripts already conform, private vulnerability reporting and Dependabot security updates enabled, no untriaged upstream Tiberius PRs/issues beyond `#483`/`#481`.
- [x] **Commits on `main` and `release/4.0`**:
  - `39fad75`: added `server.negotiated_key_exchange_group()` assertion for `X25519MLKEM768` in `mssql/src/client/tls_stream/rustls_tls_stream.rs` (`spec/post-quantum-cryptography/index.md`).
  - `67b354b`: applied Dependabot GitHub Actions PRs `#41`–`#43` (`codeql-action/{init,analyze}` 4.39.7, `install-action` 2.91.3), removed accidental `Stop Lima VM` from `cargo-test-linux`, and added Dependabot ignore rules for `sspi >= 0.24.0` and `bigdecimal >= 0.4.0`.
  - `b5d7339`: synced Lily Design System from `91880e7f9` (`bin/sync-lily.mjs`, `vite.config.js`), updated `@sveltejs/kit` 3.5.3 / `svelte` 5.61.1 / `vite` 8.4.4 in both lockfiles (2-day cooldown), added Schema.org JSON-LD (`WebSite`, `SoftwareSourceCode`, `FAQPage`) and `rustls-no-provider` mention to `+page.svelte`, updated `deploy.yml` action pins, deleted `MIGRATION_TASKS.md`.
  - `c34afa6`: harmonized `CONTRIBUTING.md`, `mssql/CONTRIBUTING.md`, `mssql/README.md`, crate/site `llms.json` (`EncryptionLevel`), `agents/site.md`, `mssql-rust-maintainer-skill/SKILL.md`, and recorded live SQL Server 2025 CU11 (`17.0.5065.9`) `tests/rustls-provider` verification (`default` 2/2, `aws-lc` 3/3, `ring` 3/3, `legacy-rustls` 1/1) in `mssql/plan.md` and `mssql/tasks.md`.
  - `f0c3817`: `chore(release): 4.1.0` (`mssql/Cargo.toml`, `mssql/CHANGELOG.md`, crate/site `llms.json`).
- [x] **Verification & cleanup**:
  - Stale `mssql/target/` and `/tmp/mssql-qemu-review.HLdGXe` removed; `cargo sweep --recursive --installed && cargo sweep --recursive --time 14` (freed 148.60 MiB on final sweep).
  - Refreshed gitignored `Cargo.lock` files within 2-day min-publish-age cooldown; `cargo deny check` ok, `cargo audit` 1 allowed warning (`RUSTSEC-2026-0441`), `cargo tree -i ring` empty.
  - Toolchains `+1.98`, `+1.99.1`, `+1.100.1` `check --all-targets --workspace` passed; `make ci-minimum-supported-rust-version` passed (`OK: MSRV 1.98 and N-1 1.99 pass`); `CI_KEEP_CACHE=1 bin/ci-local --fast` (8/8) and Windows cross-target Clippy passed; `make test-benchmarks` + `live -- --test` passed; `make test-coverage` passed (`94.48%` lines / `92.70%` functions offline).
  - Live SQL Server 2022 (`localhost,14330`): `CI_KEEP_CACHE=1 bin/ci-local --full` (10/10) + all 6 `--no-default-features` matrix legs passed.
  - Live SQL Server 2025 CU11 (`127.0.0.1:11433` + `Strict` `localhost:11433`): default (584 lib / 352 integration / 38 doctests), `--features=all` (635 lib / 474 integration / 38 doctests), and `strict::` (`rustls`, `vendored-openssl`: 1/1 each) passed.
  - Exact release commit `f0c3817`: `bin/ci-local --fast` (8/8), site build, `cargo publish --dry-run` (215 files), and live sanity tests on 2022 + 2025 CU11 (`--features=all` + `strict::`) passed.
- [x] **Release, publish & Pages**:
  - Pushed `main`, `release/4.0`, and annotated tag `v4.1.0` to GitHub, GitLab, and Codefloe.
  - Hosted [`Cargo tests` run `50603818188`](https://github.com/mssql-rust/mssql-rust/actions/runs/50603818188) passed **46/46** on `f0c381751bdc08274d8a4b9af6e42c3a48cd7759` (after one rerun of a transient macOS Lima VZ boot timeout).
  - [`publish.yml` run `50620037934`](https://github.com/mssql-rust/mssql-rust/actions/runs/50620037934) succeeded (`verify` + `publish`); **`mssql 4.1.0` live on crates.io**.
  - GitHub Release [`v4.1.0`](https://github.com/mssql-rust/mssql-rust/releases/tag/v4.1.0) created.
  - `make github-pages` exported `00a46e8a64e9d3f2421835d8f26df67d6cdd1a02` (`f31ce16..00a46e8`); [`Deploy to GitHub Pages` run `50758159278`](https://github.com/mssql-rust/mssql-rust.github.io/actions/runs/50758159278) succeeded.
  - Dependabot PRs `#41`–`#44` closed, stale PR `#23` branch deleted, `mssql-rust` notification thread `27706005643` marked done (0 open PRs, 0 unread repo notifications).
- [ ] **Open conditions**:
  - Codeberg mirror (`git@codeberg.org:mssql-rust/mssql-rust.git`) still returns `Cannot find repository: mssql-rust/mssql-rust`.
  - Next breaking-window items in `mssql/plan.md`: `#464` (`sspi` 0.24) + `bigdecimal` 0.4 (ignored in `.github/dependabot.yml` until `5.0`).

---

## Session complete, 2026-12-16, 00:10 UTC

**`mssql 4.0.3` is published to crates.io and `rustls-no-provider` (#456 / #457) is on `main` and `release/4.0`.**
This handoff was originally local.

- [x] **Pre-`4.0.3` review & fixes (`afccd59`, `2a753d8`, `19c9703`)**:
  - `afccd59`: closed no-TLS server-required encryption gap (`NegotiatedEncryption` now returns `self.encryption` so `tls_handshake` rejects before `LOGIN7`), rejected `Required`->`Off|NotSupported` and `Off`->`NotSupported` downgrades on TLS builds, updated `TLS-TRUST-9` and `4.0.3` CHANGELOG, added unit tests and `server_required_encryption_without_a_backend_fails_before_login` duplex test.
  - `2a753d8`: raised Lima VZ `limactl start --timeout` to `20m` (45m step timeout), tailed logs on failure, added `if: always()` `Stop Lima VM` step in `.github/workflows/test.yml`.
  - `19c9703`: cleaned up stale notes in `mssql-skill/references/concepts.md` and `agents/release.md`.
- [x] **`mssql 4.0.3` verified, tagged & published**:
  - Local matrix + Hosted CI run [`49634181804`](https://github.com/mssql-rust/mssql-rust/actions/runs/49634181804) passed **45/45** (including both macOS Lima VZ jobs) on `19c97036c7ddeece53a0fb42a1ae0d7c0df4cb08`.
  - Annotated tag `v4.0.3` pushed to GitHub, GitLab, and Codefloe; `publish.yml` run [`49674345229`](https://github.com/mssql-rust/mssql-rust/actions/runs/49674345229) succeeded (`verify` + `publish`); `4.0.3` live on crates.io; GitHub Release [`v4.0.3`](https://github.com/mssql-rust/mssql-rust/releases/tag/v4.0.3) created; `make github-pages` exported `3d11700`.
- [x] **Dependabot GitHub Actions PRs #36–#40 (`3dc1a6a`)**: bumped `codeql-action` 4.39.5→4.39.6, `install-action` 2.90.16→2.90.17, `psmodulecache` 6.2.1→6.4, `dtolnay/rust-toolchain` `683b588c`→`d915a31d` across `.github/workflows/`.
- [x] **Backlog #456 / #457 — `rustls-no-provider` (`f10b107`)**:
  - Added `rustls-no-provider` feature (`tokio-rustls` without `aws_lc_rs`, retaining `aws_lc_rs` + `rustls_`/`prefer-post-quantum` on `rustls = ["rustls-no-provider", ...]`); updated TLS gates across crate & tests; kept `ring` banned in `mssql/deny.toml` and absent from `mssql/Cargo.lock`.
  - Added excluded contract workspace `mssql/tests/rustls-provider/` and CI job `rustls-provider-contract` (+ `clippy` and `msrv` checks), README/skills/`llms.json`/CHANGELOG/plan/tasks/issues updates.
  - Verified `cargo tree` (zero crypto backends), `RUSTFLAGS="-Dwarnings"` contract legs (`default` 2/2, `aws-lc` 3/3, `ring` 3/3, `legacy-rustls` 1/1), lib tests (`rustls-no-provider,tds73` 582/582, `rustls` 570/570), clippy -D warnings (4 configs), MSRV 1.98, `cargo deny check`, `cargo audit`, `npm run build`, and live SQL Server 2022 CU27 (`16.0.4315.2`, `localhost:14330`, `aws-lc`/`ring` via `rustls-no-provider` + `default`/`rustls`/`vendored-openssl` suites).
  - Note: SQL Server 2025 CU11 on port `11433` passed all 352 default, 474 `all`, and `Strict` checks on `19c9703` (`4.0.3`), but could not be re-run after `f10b107` because an unrelated container (`fhir-mssql-db`) bound port `11433`.
  - Fast-forwarded `release/4.0` to `main` and pushed `f10b107` to GitHub, GitLab, and Codefloe; ran `make github-pages` (`f31ce16`).
- [ ] **Open condition/next window**:
  - Check Codeberg mirror (`git@codeberg.org:mssql-rust/mssql-rust.git` still returns "Cannot find repository").
  - Re-verify SQL Server 2025 CU11 (`11433`) once `fhir-mssql-db` releases host port `11433`.
  - Next breaking-window items in `mssql/plan.md`: `#464` (`sspi` 0.24) + `bigdecimal` 0.4.

---

## Historical Notes (2026-12-15 and earlier)

**4.0.3 is merged and pushed. No tag, crates.io publication, GitHub
Release or Pages deployment yet.** The user asked to save and exit.
This handoff was originally local. The notes below predate this update.

- [x] Committed the verified release procedure (`b02d661`) and 4.0.3
  metadata (`21572263c1a71c085e471b429b60c6dc6413ad54`). These ship the
  #305 encryption fix and #481 nullable smallmoney fix. Fast-forwarded
  `main` and pushed both `main` and `release/4.0` to GitHub, GitLab and
  Codefloe. Currently on `main`. No tracked changes.
- [ ] Codeberg rejected both branches with "Cannot find repository".
  Its API returned 404 for both the repository and the mssql-rust
  organization. Check access or the mirror URL. No force push.
- [x] On 2157226, build, fmt, 584 library tests, all three Clippy checks,
  Rust 1.98, cargo-deny and cargo-audit passed (allowed pin-utils warning).
  `cargo publish --dry-run` packaged and verified the correct SHA.
  `npm ci`, audit, site build and exported llms.json comparison passed.
- [x] SQL Server 2022 CU27-GDR passed seven configurations. SQL Server
  2025 CU11 passed 352 default integration tests. Logs are under
  `mssql/target/v403-*.log`.
- [x] The SQL Server 2025 CU11 `--features all` suite passed all 474
  integration tests. Both Strict login checks passed (rustls and
  vendored-openssl). The local matrix finished successfully on 2157226.
- [ ] [Cargo tests run 49577202575](https://github.com/mssql-rust/mssql-rust/actions/runs/49577202575)
  was at 41/45 successful with no failures and both macOS jobs setting
  up Docker. Local watcher stopped. Hosted CI continues independently.
- [ ] When resuming, recheck the exact SHA and rerun the release matrix
  in the publishing session per `mssql/spec/ai-release-authorization`.
  Follow `mssql-rust-maintainer-skill/references/release-checklist.md`.
  After green checks, verify the version is still available, create and
  push annotated `v4.0.3`, dispatch `gh workflow run publish.yml --ref v4.0.3`,
  verify crates.io, create the GitHub Release and run `make github-pages`
  on main. Last published version at handoff was 4.0.2.

## Local review, 2026-12-15

Current through `fd00bd5` on `release/4.0`. The older session notes below
are historical. Nine local commits since `cb324f5`. No pushes or releases.

- [x] Closed the remaining #305 no-backend encryption gap (`bad863b`) and
  fixed nullable smallmoney metadata (#481, `a53723d`). See Unreleased.
- [x] Re-resolved the ignored Cargo lockfile after cooldown, including
  p521 0.14.1. Fixed the clean test build (`cfc9328`), removed obsolete
  audit exceptions (`002223e`) and updated SvelteKit to 3.5.2 (`02553f9`).
  Kept sspi 0.23.1 because upgrading breaks an actual downstream consumer.
- [x] Checked fmt, Clippy (including Windows cross-target), Rust 1.98,
  cargo-deny, cargo-audit (allowed pin-utils warning), site build and npm
  audit. Seven SQL Server 2022 configurations passed. SQL Server 2025
  CU11 passed all 474 integration tests with the `all` feature and both
  Strict login checks. No lossy_codepage failures.
- [ ] Watch the first hosted Intel macOS run with `afdbc9f`. The previous
  Homebrew QEMU install timed out twice in 49002252283. Verified the
  Lima download, CLI and mocked workflow locally, pending a hosted boot.
- [ ] Recheck the Codeberg repository and permissions before mirror sync.
  SSH reported "Cannot find repository" and HTTPS returned 404. Codefloe
  was still at `489a356`. No SSH configuration changes.
- [ ] Next feature in `mssql/plan.md` is #456 / #457. Provider precedence
  tests landed in `2b866f5`. The opt-in build without AWS-LC remains open.

## Work in progress (saved 2026-12-09)

- **Branch**: `release/4.0` at `09cc5cf`, 4 commits ahead of the remotes, **not pushed**:
  - `ddfaab7` ci: build macOS tests while SQL Server starts (background `cargo test --no-run`, joined before `Run tests`); cancel superseded PR runs (`concurrency`, PR only; push runs get a per-run group).
  - `f556116` docs: issue template, security contact link, PR template.
  - `95284d0` test: cargo-fuzz target `token_stream` in `mssql/fuzz/` (own workspace, excluded from the package), `mssql::fuzz` behind the internal `fuzzing` feature; 1,555,149 runs in 120 s, no findings.
  - `09cc5cf` ci(deps): codeql-action init+analyze 4.39.5, cargo-deny-action 2.1.5 (cargo-deny 0.22.2; config passes, warns RUSTSEC-2026-0441 ignore not detected though `cargo tree` still finds pin-utils, ignore kept), install-action 2.90.15.
- **Next steps** (each needs the user's go-ahead):
  1. Push `release/4.0` (`git push origin`, all four mirrors); CI runs via draft PR #34.
  2. Compare macOS step times with run 48250566126 (21.6 / 19.3 min; Set up Docker 7.4, Start SQL Server 4.9–5.7, Run tests 7.0 / 4.2); confirm the `concurrency` block is accepted and the new action pins pass (cargo-deny job on 0.22.2).
  3. Fast-forward `main` and push; Dependabot #27/#28/#29 should then close themselves.
  4. Re-run the full verification matrix at the new head (needs SQL Server 2022 on 14330 and the 2025 VM on 11433).
  5. CHANGELOG: nothing added for the internal `fuzzing` feature; add a line only if the user wants it.
- cargo-deny 0.22.2 is installed in the session scratchpad only (lost on reboot); local `cargo deny` is still 0.20.2.

## Project update, 2026-12-10 (`69c45aa..cb324f5`, tag `v4.0.2`)

- [x] `docs/audits/` and `audits/` are empty: nothing to assess.
- [x] Not applicable (re-checked): no CC-BY-NC-SA, no Postgres, no mimalloc/chrono/ring/cron/tarpaulin; Rust 1.100.1 is current, MSRV 1.98 (N-2) correct; profiles, `rust-toolchain.toml`, Makefile and bin scripts as required; one worktree; one fuzz target (used); private vulnerability reporting on; post-quantum spec already implemented (aws-lc-rs, `prefer-post-quantum`).
- [x] `69c45aa` — quiet cargo's `unused_dependencies` warning for `openssl-probe` under `--all-features` (rustls wins, the OpenSSL connector isn't compiled).
- [x] `71ab143` — release 4.0.2 (CeCILL-B option is the user-facing change); llms.json versions, skills de-staled.
- [x] Verified this session: fmt; clippy -D warnings (default, rustls, vendored-openssl, `--features=all`, `--all-features`); lib 634/0; doctests 38/0 (need a live server); live `--features all` 474/0 on SQL Server 2022 (14330) and 2025 CU11 VM (11433); MSRV script 1.98 + 1.99 OK (needs `MSSQL_TEST_CONNECTION_STRING`, else it hits whatever answers on :1433); `npm run build`; `cargo publish --dry-run`. `cargo sweep`: nothing to clean.
- [x] Pushed `release/4.0`; draft PR #35 for CI. First run 48522955138: both macOS jobs hung in "Set up Docker" for 50+ min (no step timeout, so the retry never ran); cancelled. `21b61db`: 15-min timeout on the first attempt (falls into the retry), 20 on the retry, background test build at `nice -n 19`. Rerun 48/48 green; macOS Docker setup 8.7 and 12.5 min (close to the 15-min limit: raise it if the first attempt starts timing out), test build already done when joined, jobs 19.2 and 24.6 min (baseline 21.6 / 19.3, so no clear saving yet).
- [x] `main` fast-forwarded, `main` + `v4.0.2` pushed to all four mirrors (Codefloe needed a second push once); PR #35 merged by the fast-forward. `publish.yml` run 48538034676 (verify + publish) succeeded: **mssql 4.0.2 on crates.io**; GitHub release v4.0.2 created. `make github-pages`: export `b52edfd`.
- [x] Dependabot #27, #28 closed themselves on the main push. #29 came back as install-action 2.90.16 (released 2026-12-06): applied in `76b1e01`, pushed to `main`.
- [x] CI on main broke on runner problems, fixed in three commits: `56b393c` reverts the background macOS test build (ddfaab7; Docker setup went wrong in 3 of 4 runs with it, the green one saved nothing); `489a356` cleans up a timed-out Lima VM before the retry, 25-min limits; `cb324f5` adds `.github/scripts/install-linux-deps.sh` (adds the Ubuntu archive when an ubuntu-26.04 runner lacks it, so `libkrb5-dev` resolves) and frees a hung `brew install qemu` lock. Main run 48603222046 on `cb324f5`: 45/45 green.
- [ ] **Codeberg push fails: `git@codeberg.org: Permission denied (publickey)`** (2026-12-10 17:22 UTC; worked at 11:48). GitHub, GitLab, Codefloe accept the key. Codeberg and Codefloe are at `489a356`, missing `cb324f5`. Fix the Codeberg SSH key, then `git push origin release/4.0 main`.
- [ ] Watch: macOS "Set up Docker" timings on the next few runs (7–15 min, limit 25), and whether the apt fallback ever prints "adding one for resolute".
- [ ] **Held by the 2-day min-publish-age cooldown** (retry on/after 2026-12-11): jiff 1.1.1, serde 1.0.230, env_logger 0.11.13 (lock-only); @sveltejs/kit 3.5.2 (site); **p521 0.14.0 is yanked** (sspi 0.23.1 → picky rc.27), 0.14.1 published 2026-12-10 — `cargo update -p p521` then `cargo deny check` (local deny fails on the yank until then); **sspi 0.24.0** (published 2026-12-10, `sspi-rs` feature, semver-major for sspi but internal to mssql) — try the bump and a `--features sspi-rs` check.
- [ ] bigdecimal 0.3 → 0.4 is a public-API (breaking) change: candidate for 5.0 only.
- [ ] GitHub notifications: none for mssql-rust; the inbox's items belong to other projects (left untouched).
- [ ] Watch: `lossy_codepage::*` flake (see below) — 0 failures today on 2022 or 2025.

## Repository & Branch State

- **Repository root**: `~/git/mssql-rust/mssql-rust`
- **Branch**: `release/4.0` at `44d3f28`, pushed to all four mirrors. Draft PR #34 (CI only, not for merge) runs CI on the branch.
- **Upstream queues**: Upstream Tiberius PR and issue triage remain in `mssql/tasks.md`, `mssql/issues.md`, and `mssql/plan.md` (left unmodified per `AGENTS.md` and `agents/pr-triage.md`).

## Completed & Committed Work (`f5af1f3..def0c29`)

- [x] **`f5af1f3` — `fix(tls): finish aws-lc-rs and post-quantum spec integration`**: added `post-quantum-cryptography` to `spec/index.md` and `mssql-rust-maintainer-skill/SKILL.md`; banned `ring` and removed unused `BSD-2-Clause` in `mssql/deny.toml`; updated `Config::rustls_crypto_provider` docs (`mssql/src/client/config.rs`), renamed `default_provider()` (`mssql/src/client/tls_stream/rustls_tls_stream.rs`), and updated backlog notes.
- [x] **`f9dc5a3` — `fix: preserve procedure outputs in QueryStream::columns`** (Dec 7 audit finding 1): routed tokens consumed by `QueryStream::columns()` through `note_return_token`, added unit and live SQL Server 2022 tests (`mssql/tests/call_procedure.rs`), and updated `mssql/CHANGELOG.md`.
- [x] **`f854073` — `fix(time): round legacy datetime ticks, validate offsets, and decode legacy smalldatetime`** (Dec 7 audit findings 2, 5, 6): checked `try_offset_minutes` and `try_legacy_datetime` in `mssql/src/tds/time.rs`, added non-`tds73` `ColumnData::SmallDateTime` `FromSql` arms for `time` and `jiff`, and verified with unit and live SQL Server 2022 tests.
- [x] **`411d8f5` — `fix(docker): protect existing containers in test-server.sh (SS25-5)`** (Dec 7 audit finding 3): labeled created containers, inspected existing containers before `up`/`down`, refused to overwrite/remove unowned containers (`mssql/docker/test-server.sh`), and verified with `mssql/tests/test_server_script.rs`.
- [x] **`23a7551` — `fix(query): set Query::MAX_PARAMETERS to 2098 and reject excess bindings locally`** (Dec 7 audit finding 4): lowered `Query::MAX_PARAMETERS` to `2098`, added `ProcParam::MAX_PARAMETERS = 2100`, added local excess-parameter errors in `mssql/src/client.rs`, and verified with unit, doctest, and live SQL Server 2022 boundary tests.
- [x] **`def0c29` — `fix(docs): fix aad-auth example query and tighten landing-page claims`** (Dec 7 audit findings 7 & 8): fixed `SELECT @P1, @P2` in `mssql/examples/aad-auth.rs` and `mssql/src/lib.rs`, drained/checked row output via `verify_query`, aligned `mssql-rust.github.io/src/routes/+page.svelte` FFI and CI-trigger wording, and verified offline/live `aad-auth` test plus `npm run build`. All 8 findings in `docs/audits/codex/2026-12-07.md` are resolved.

## Done on 2026-12-08 (`3c5214c..8b065fe`)

- [x] `3c5214c` — QEMU Windows Server 2025 + SQL Server 2025 CU11 provisioning script (`bin/`), with the base64 and SSEI fixes. SQL Server 2025 CU11 is online at `127.0.0.1:11433` (`~/.mssql-rust-qemu/test.env`).
- [x] `1be266c` — Step 7 test speedups and `docs/audits/codex/testing.md`.
- [x] `cea8379`, `8b065fe` — `cargo fmt` fixes.
- [x] `b30fcdb` — **LOG-5** closed: six routine TLS events INFO → DEBUG, tracing-capture test, spec updated.
- [x] `49fdabc` — macOS native-tls fix: each PRELOGIN-wrapped handshake flight is now one TDS packet (Security.framework flushed per record; SQL Server closed the connection). native-tls live suite on macOS: 932 passed vs SQL Server 2022 (was 340 failed).
- [x] `40afe51` — **TLS-TRUST-4, native-tls half**: TLS 1.2 minimum, 1.2 maximum below Strict.
- [x] `1cd5e5c` — **TLS-TRUST-4 closed**: vendored-openssl connector on `openssl` directly (TLS 1.2 cap below Strict, `tds/8.0` ALPN on Strict, safe `BioBuf` stream, `openssl_probe::probe()`), ClientHello wire tests for vendored-openssl and native-tls. Live vendored-openssl: 932/0 vs SQL Server 2022, 928/4 vs 2025 (custom-cert only).
- [x] `66542ab` — CI clippy `--all-features` fix: ClientHello test helpers were dead code with rustls selected (broke on `1cd5e5c`).
- [x] `c8004fb` — **#472 SQL Server 2025 `json`/`vector`**, reimplemented with the triage defects fixed; live 2025 CU11 959/4 (custom-cert), 2022 963/0; 2025 CI jobs now blocking. Also fixes: unsupported column type 244 when another session's cached plan hands over `json`; garbled bulk `json` under UTF8_SUPPORT.
- [x] `bc4f8d5` — `tests/attention.rs` reports how the cancelled query ended (after a one-off macOS CI failure).
- [x] `4d7bbcd` — `QueryStream::copy_utf8_into` (upstream #476 proposal B) and #477 precision tests, from a review of jovanpop-msft's upstream reports (`mssql/issues.md`). Live 2022 and 2025 CU11.
- [x] `b9c5d00` — jiff 1.1.0, rustls 0.23.48, both `rust-toolchain.toml` pinned to 1.100.1.
- [x] Live verification on 2026-12-08: SQL Server 2022 (port 14330) native-tls 932/0, rustls 924/0, vendored-openssl,tds73 932/0; SQL Server 2025 VM native-tls 928/4 and rustls 920/4 (the 4 are `custom-cert`, which needs the repo CA's server certificate).

## Project update, 2026-12-09 (`d02da54..f4ea0cc`, tag `v4.0.1`)

- [x] Audits reviewed, recorded below, deleted; `SECURITY.md` added (`d02da54`).
- [x] Deps: windows-sys 0.101, openssl-probe 0.2 (API change handled), pretty-hex 0.5; Actions per Dependabot #26–#30; site SvelteKit 3.5.1, Svelte 5.60.2, Vite 8.4.1 (`b6e7dce`, `f38e9b0`). Held back by the min-publish-age cooldown: jiff 1.1.1, serde 1.0.230, @sveltejs/kit 3.5.2.
- [x] Integration tests folded into `tests/main.rs` (`ae0fca5`); `tls_trust_native_system_roots` stays separate (process-wide `SSL_CERT_FILE`).
- [x] llms.json/llms.txt, skills, site badge refreshed (`aae8c06`); MSRV script N-1 lookup fixed (`0f430b3`); 4.0.1 bumped and tagged (`f4ea0cc`).
- [x] Not applicable: no CC-BY-NC-SA license, no Postgres, no mimalloc, no chrono, no cron, coverage already on cargo-llvm-cov, profiles/Makefile/bin already as required, one worktree, no fuzz targets. Private vulnerability reporting already on.
- [x] **Declined: aws-lc-rs → ring.** `spec/post-quantum-cryptography` requires aws-lc-rs (ring has no X25519MLKEM768) and `deny.toml` bans ring.
- [x] Pushed `release/4.0`, `main`, `v4.0.1` (all four mirrors); CI 45/45 on `f4ea0cc`; `publish.yml` run 48253525398 published mssql 4.0.1; GitHub release created.
- [x] `make github-pages` (site deploy): done 2026-12-09 (export `bafab22`, Pages run 48298263129).
- [x] Dependabot closed #26, #30, #33 itself after the push; stale branches gone.
- [x] (applied 2026-12-09 on `release/4.0`, plus codeql `init`; PRs close once on main) Dependabot reopened #27 (codeql 4.39.5), #28 (cargo-deny-action 2.1.5), #29 (install-action 2.90.15) as newer bumps: apply once past the cooldown.
- [ ] Watch: `lossy_codepage::*` failed once (both tests) in ~10 full `--features=all` runs on the emulated 2025 VM after the fold; error text lost; 0 in 9 reruns. Both tests `CREATE DATABASE`; if it recurs, capture the error and consider serialising them.

## Audit review, 2026-12-09

Four reports were in `docs/audits/`; all are now deleted (their findings are recorded here and in git history).

- **`codex/2026-12-07.md`** (repository audit, 8 findings): all fixed — `f9dc5a3` (procedure outputs), `f854073` (datetime ticks, offsets, smalldatetime), `411d8f5` (test-server containers), `23a7551` (`MAX_PARAMETERS` 2098), `def0c29` (aad example, landing page). Nothing left.
- **`gpt-6-2-astra-high.md`** (audit of `v3.0.0`): all fixed — `url` advisory (`cargo deny` clean), decimal precision (`1b7bcdc`, `1d941cf`, #477 test), MSRV CI (`584531e`), exact money (`0535bcc`), TRACE redaction (`35061c0`). Nothing left.
- **`codex/testing.md`** (test speed): items 3 and 4 done in `1be266c`; items 1 and 2 are open (below).
- **`mistral-medium-3-5-high/index.md`** (a 2026-11-18 catalog of ~120 ideas): mostly done since (clippy/fmt/deny, `#[non_exhaustive]`, SQL Server 2025, json, sql_variant, MSRV CI, cross-platform CI, coverage, benches, zeroized credentials, release automation) or out of scope for a maintenance fork (query builder, pooling, ORM-like helpers, CLR UDTs, Service Broker, analytics, telemetry, social accounts, translations). Kept only the items below.

Tasks, in priority order:

1. [x] **Add `SECURITY.md`** pointing to GitHub private vulnerability reporting (enabled) — mistral S-038. Done 2026-12-09.
2. [~] **Compile macOS tests while SQL Server starts** (committed `ddfaab7`, not pushed; needs a CI run to compare against run 48250566126: macOS 21.6 and 19.3 min, of which Set up Docker 7.4, Start SQL Server 4.9–5.7, Run tests 7.0/4.2) (codex testing 1): run `cargo test --no-run` with the cell's features in the background during Docker/Lima setup, join it with an explicit exit check before `Run tests`. Expected saving up to 8–12 min on the slowest job; measure paired runs on one SHA.
3. [-] **Dropped 2026-12-09, measured not worth it**: in run 48250566126 every Linux `Run tests` step (warm rust-cache build plus run) took 0.4–1.0 min and no Linux job exceeded 2.3 min; the wall clock is set by macOS (19–22 min) and Windows (up to 13 min), so an archive upload/download would cost about what it saves. Original item: **Build each Linux feature configuration once, run it on all five servers** (codex testing 2): pilot one configuration with a nextest archive; 35 builds become 7. Compare archive transfer against compile time first.
4. [x] **Issue and PR templates** (committed 2026-12-09; plus `.github/ISSUE_TEMPLATE/config.yml` linking private vulnerability reporting) (mistral S-052–S-054): `.github/ISSUE_TEMPLATE/bug_report.md` (crate version, features, OS, SQL Server version, reproduction) and `.github/PULL_REQUEST_TEMPLATE.md` (tests, CHANGELOG, clippy, fmt).
5. [x] **Cancel superseded PR runs** (committed 2026-12-09; push runs get a per-run group so main pushes are never cancelled) (mistral S-048): `concurrency: { group: ${{ github.workflow }}-${{ github.ref }}, cancel-in-progress: true }` in `test.yml` for `pull_request` events only.
6. [x] **Fuzz the TDS token decoder** (written 2026-12-09, uncommitted: `mssql/fuzz/` target `token_stream`, `src/fuzz.rs` behind the internal `fuzzing` feature, CONTRIBUTING "Fuzzing"; 1,555,149 runs in 120 s, no findings; fuzz crate checks on 1.98 and 1.99.1) (mistral L-012/M-036): a `cargo fuzz` target over `TokenStream` decoding of arbitrary bytes; compile-checked by `bin/make-ci-minimum-supported-rust-version`.

## Remaining Backlog

- [x] **Release 4.0.0**: version-bump commit `7921dd6` ("chore(release): 4.0.0") made 2026-12-08; local `main` fast-forwarded to it. Matrix on `7921dd6`: fmt, clippy (default, `--features=all`, `--all-features`), `cargo +1.98 check`, `cargo deny` (after re-applying the approved serde_json 1.0.157 to the local lock), rustdoc `-D warnings`, 38 doctests, publish dry-run as 4.0.0 all clean; live default 973/0 on SQL Server 2022 and 2025, `--features=all` 1146/0 on both (2022 needs a connection string without `IntegratedSecurity=true` under `--features=all`). One unexplained one-off: `json_vector::vectors_round_trip_with_every_setting` failed once in a parallel 2022+2025 run, output lost; 0 failures in 9 reruns. CI green on `7921dd6` (push run 45/45; PR run 45/45 after rerunning one macOS slow-writer timeout flake, fixed in `6f1d56d`). Tagged `v4.0.0` (annotated, on `7921dd6`); `publish.yml` run 48235219596 succeeded; mssql 4.0.0 on crates.io 2026-12-09.

- [x] **Close `LOG-5`** (done in `b30fcdb`) (`mssql/spec/sensitive-data-in-logs/index.md` and `mssql/spec/sensitive-data-in-logs/README.md`):
  - Move the 6 remaining routine TLS `Level::INFO` events to `Level::DEBUG`:
    - `mssql/src/client/tls_stream/native_tls_stream.rs:85` (`"Using default trust configuration."`)
    - `mssql/src/client/tls_stream/opentls_tls_stream.rs:84` (`"Using default trust configuration."`)
    - `mssql/src/client/tls_stream/rustls_tls_stream.rs:381` (`"Using the caller's certificate verifier."`)
    - `mssql/src/client/tls_stream/rustls_tls_stream.rs:387` (`"Using default trust configuration."`)
    - `mssql/src/client/tls_stream/rustls_tls_stream.rs:392` (`"Using webpki-roots trust configuration."`)
    - `mssql/src/client/tls_stream/rustls_tls_stream.rs:429` (`"Performing a TLS handshake"`)
  - Add a `tracing` capture unit test asserting `TrustConfig::Default` / `TrustConfig::RustlsVerifier` emit only `DEBUG`-or-lower events and `TrustConfig::TrustAll` emits `WARN`.
  - Update both `mssql/spec/sensitive-data-in-logs/index.md` and `mssql/spec/sensitive-data-in-logs/README.md` identically.
- [x] **Close `TLS-TRUST-4`** (done in `40afe51` and `1cd5e5c`) (`mssql/spec/tls-trust-configuration/index.md` and `mssql/spec/tls-trust-configuration/README.md`):
  - `mssql/src/client/tls_stream/native_tls_stream.rs`: call `builder.min_protocol_version(Some(native_tls::Protocol::Tlsv12))` unconditionally, and call `builder.max_protocol_version(Some(native_tls::Protocol::Tlsv12))` when `config.encryption != crate::EncryptionLevel::Strict`.
  - `mssql/src/client/tls_stream/opentls_tls_stream.rs` (`vendored-openssl`): `opentls 0.2.1` omits the `build.rs` that sets `cfg(have_min_max_version)` in `opentls`, leaving `max_protocol_version(Some(Protocol::Tlsv12))` a no-op that still offers TLS 1.3, and does not expose ALPN. Depend directly on the already-locked `openssl` (`0.10.82` with `features = ["vendored"]`) and `openssl-probe` (`0.1.6`) crates under `vendored-openssl` (keeping `opentls` for `pub impl From<opentls::Error> for Error`), enforce `set_min_proto_version(Some(SslVersion::TLS1_2))`, `set_max_proto_version(Some(SslVersion::TLS1_2))` below `Strict`, and `set_alpn_protos` for `tds/8.0` on `Strict` over a safe-Rust `BioBuf` async stream.
  - Enable `TDS_ALPN_PROTOCOL_NAME` in `mssql/src/client/tls_stream.rs` for all three TLS backends, add ClientHello wire-inspection unit tests in both `native_tls_stream.rs` and `opentls_tls_stream.rs`, update `mssql/spec/tls-trust-configuration/index.md`, `mssql/spec/tls-trust-configuration/README.md`, and `mssql/CHANGELOG.md`.
- [ ] **Run full verification matrix** (re-run 2026-12-08 at `b9c5d00`: fmt, clippy default/rustls/vendored-openssl/`--features=all`/`--all-features` and both Windows-target lines clean; `cargo +1.98 check` clean; `npm run build` clean; live suites pass. `cargo deny check` clean after `serde_json` 1.0.154 → 1.0.157 in the local (untracked) lock, past the min-publish-age cooldown with the user's approval (RUSTSEC-2026-0649/0650 and one more; dev-dependency only). CI clippy failed on `b9c5d00` because the toolchain pin skips the `stable` Windows target: fixed in `44d3f28`. live Strict verified 2026-12-08 on the 2025 VM, which now has a test-CA certificate):
  - `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings` (default, `--features=all`, `--all-features`), `cargo +1.98 check --all-targets --workspace`, `cargo deny check`.
  - Offline unit tests (`cargo test --lib`) and live SQL Server 2022 suites (`rustls,tds73,jiff,time,rust_decimal,bigdecimal,serde,rustls-webpki-roots`, `vendored-openssl,tds73`, `rustls,time`, `rustls,jiff` against `localhost:14330`).
  - `npm run build` in `mssql-rust.github.io/`.
- [x] **Build `mssql/plan.md` 4.0 item 4 — `#472` (SQL Server 2025 `json` and `vector`)**:
  - Check `~/.mssql-rust-qemu/test.env` (`localhost:11433`). Once SQL Server 2025 CU11 is online, triage upstream `tiberius-rs/tiberius` PR `#472` per `agents/pr-triage.md`, address the checked-arithmetic and encoding defects listed in `mssql/tasks.md`, and verify live (`SS25-7`/`SS25-9`).
