# Speeding up test automation

**7 December 2026 · Reviewed tree `86c4294e6c57`**

**Start with the two macOS jobs.** A macOS job finished last in each of three successful pull-request runs. On those jobs, Cargo spent 8m28s to 11m41s compiling *after* Docker and SQL Server were ready. Compilation needs the toolchain and dependencies. Only execution needs the database. Overlapping the two is the first experiment I would run. Linux has the larger opportunity to reduce total runner time.

## What took the time

These runs used the same 35-cell Linux matrix, three Windows cells and two macOS cells as the reviewed tree. Elapsed time runs from workflow creation to completion. The three middle columns describe the last-finishing macOS job. Setup includes Docker, retry/cleanup when needed, Compose installation and SQL Server startup. The compilation figure comes from Cargo's own log and is **part of** the test step. Linux runner-minutes sum the 35 jobs' individual elapsed durations and exclude queue time.

| Successful PR run | Workflow elapsed | macOS setup | macOS test step | Compilation within test step | Linux runner-minutes |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Release branch](https://github.com/mssql-rust/mssql-rust/actions/runs/46529760632) | 53m59s | 37m29s | 14m41s | 11m41s | 85.6 |
| [Rust cache update](https://github.com/mssql-rust/mssql-rust/actions/runs/46538616665) | 30m51s | 15m35s | 10m42s | 8m28s | 69.0 |
| [Tool installer update](https://github.com/mssql-rust/mssql-rust/actions/runs/46538637799) | 53m31s | 20m48s | 15m54s | 10m55s | 81.1 |

These are historical measurements, all from 30 November–1 December. They predate the latest rustls provider change. The last macOS job in the tool-installer run also started 13m25s after workflow creation. Track queue time separately when evaluating a change. [Release job log](https://github.com/mssql-rust/mssql-rust/actions/runs/46529760632/job/142240258076) · [Cache-update job log](https://github.com/mssql-rust/mssql-rust/actions/runs/46538616665/job/142271123546) · [Installer-update job log](https://github.com/mssql-rust/mssql-rust/actions/runs/46538637799/job/142271194976)

## Changes to try, in order

### 1. Compile macOS tests while the database starts

After checkout, toolchain selection and cache restore, start `cargo test --no-run` with that cell's feature flags while Docker/Lima provisions SQL Server. Capture the build log and exit status. Join the build and database-readiness checks before the existing `cargo test` step, using the same target directory, flags and checkout. Preserve the retry on VM setup, certificate fixtures and executable doctests. A background build needs an explicit failure check so a compiler error cannot disappear behind a successful setup step. [macOS workflow](../../../.github/workflows/test.yml#L413)

The measured compile times put an upper bound of roughly **8–12 minutes** on what perfect overlap could save those individual jobs. VM startup and native compilation compete for CPU, memory and disk. Run the two macOS cells on the same SHA with and without overlap, record peak memory and both finish times, then compare end-to-end workflow latency. Either cell can become the last to finish.

### 2. Build each Linux feature configuration once and reuse it across database versions

Five server versions run the same seven feature configurations. Database version is selected at runtime. The existing Rust cache already shares a feature-specific key across databases. A cache hit still leaves each job invoking Cargo and running the same library tests. In the sample, the Linux `Run tests` steps alone summed to **30.3–46.5 runner-minutes** per workflow. SQL Server start and readiness summed to another **13.2–14.4**. [Linux matrix, cache and test invocation](../../../.github/workflows/test.yml#L106)

Pilot one feature configuration. Build its integration executables on the same Linux runner image, publish one test archive, then run it on all five database cells. Run server-independent library tests once per feature configuration. Keep live integration and database-dependent doctests against each server, including SQL Server 2025 on pull requests. Nextest supports building and running archives, but the current profile serializes all integration tests. Check execution time under that profile before expanding it. Keep fixture files available at the paths compiled into the tests. [Test groups](../../../mssql/.config/nextest.toml#L22) · [Live doctest](../../../mssql/src/client.rs#L214) · [SQL Server 2025 requirement SS25-8](../../../mssql/spec/sql-server-2025-testing/index.md#requirements)

Across the full Linux matrix this would turn **35** builds of the integration executables into **7**, while retaining all 35 feature/database executions. That count is structural. The time saved depends on cache hits, archive size, upload/download time and the new dependency on the build job. Compare those costs against the current 69–86 Linux runner-minutes and record time to the first live failure. If transferring the archives costs more than compiling, the smaller change is to deduplicate the server-independent tests alone.

### 3. Remove a 1 GiB allocation from a length-boundary test

One default library test constructs `"x".repeat((1 << 30) + 1)` to select a SQL type name. Running only this test under `/usr/bin/time -l` on arm64 macOS passed in **0.11s** and reached **1,081,589,760 bytes maximum RSS**. The assertion needs a length. Extract the length decision and test the threshold and its two neighbors as integers. Keep a small end-to-end string case and the existing collation assertion. Re-run the isolated test and compare peak RSS. This saves memory on every applicable feature leg and is especially relevant on runners doing concurrent builds. [Boundary test](../../../mssql/src/tds/codec/column_data.rs#L1521) · [Type selection](../../../mssql/src/tds/codec/column_data.rs#L151)

### 4. Use Cargo for fast local unit feedback and narrow nextest's serial group

On this arm64 Mac, four warm-target runs per command passed the same 552 default library tests. Command order alternated. The times include Cargo startup, the configured local runner and test execution.

| Command from `mssql/` | Wall time in run order | Median |
| --- | --- | ---: |
| `cargo test --locked --lib --quiet` | 0.89s, 0.45s, 5.35s, 0.71s | 0.80s |
| `cargo nextest run --locked --lib` with pass output suppressed | 5.66s, 5.15s, 11.71s, 11.99s | 8.69s |

For an edit to the library, start with `cargo test --lib <test-name>`, then the relevant feature leg. Keep nextest for cases that benefit from process isolation, test selection or archive reuse. Its blanket `kind(test)` filter places even server-free integration binaries in a one-thread group. Exempt the JSON round-trip and local TLS binaries first. Preserve isolation for process-global trust settings, and inspect tests that share database objects before relaxing their scheduling. Verify the resulting assignments and compare elapsed time and failures at fixed concurrency. [Nextest configuration](../../../mssql/.config/nextest.toml#L22) · [Server-free serde tests](../../../mssql/tests/serde.rs#L1) · [Local TLS tests](../../../mssql/tests/tls_local.rs) · [Process-wide trust fixture](../../../mssql/tests/tls_trust_native_system_roots.rs#L1)

## How to evaluate the pilot

Use paired runs of the same revision and feature flags, recording cold and warm caches separately. Capture workflow elapsed time, queue time, last-finishing job, total runner-minutes by OS, and failures or retries. Compare test names/counts by platform, feature set and database, including Tokio and smol variants and doctests. Retain the live SQL Server 2022 coverage run and its greater-than-95% line and function gates. The hosted measurements above describe the baseline. The proposed CI changes still need a timed pilot. [Runtime test generation](../../../mssql/runtimes-macro/src/lib.rs#L37) · [Coverage job](../../../.github/workflows/test.yml#L194) · [Coverage thresholds](../../../mssql/scripts/check-coverage.sh)
