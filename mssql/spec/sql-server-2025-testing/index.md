# Testing against SQL Server 2025

How the `mssql` crate is tested against SQL Server 2025. SQL Server 2025
adds what no earlier version has: the `json` and `vector` types (upstream
Tiberius #472), which need 17.0 CU11 or later. It is also a second server,
after 2022, to verify TDS 8.0 Strict encryption and UTF8_SUPPORT against.
A claim that the crate handles any of these is only as good as a live run
against a real 2025 server.

The key words MUST, MUST NOT, SHOULD and MAY follow RFC 2119 and RFC 8174.
Requirements are cited by ID (for example `SS25-2`).

## Requirements

- **SS25-1. The image comes from Microsoft's container registry.** The
  server MUST be `mcr.microsoft.com/mssql/server`, Microsoft's own image.
  Mirrors, rebuilt images and third-party SQL Server images MUST NOT be
  used. Tags are listed at
  `https://mcr.microsoft.com/v2/mssql/server/tags/list`.
- **SS25-2. The tag is pinned to a cumulative update.** The dockerfile
  MUST name a specific tag of the form `2025-CU<n>-ubuntu-<version>`, at
  CU11 or later, not `2025-latest`. A floating tag would change the
  server under the test suite with no commit to show it. Moving to a newer
  CU is a deliberate one-line change, made on its own and verified with
  the full live suite.
- **SS25-3. It fits the existing test-server layout.** The image MUST be
  built by `docker/docker-mssql-2025.dockerfile`, written like the 2022
  one with the same test CA in `certs/`. Its own `docker-mssql-2025.conf`
  MUST enable TLS 1.2 and 1.3 for Strict. Compose MUST set the hostname
  to localhost. The Strict CI job uses a localhost server certificate. `docker-compose.yml` MUST have an `mssql-2025`
  service with `platform: linux/amd64` on port 1433, like the others.
  `docker/test-server.sh` then starts it with `IMAGE=mssql-2025`.
- **SS25-4. Docker or Podman.** Either engine MAY run it; both run the
  same image. Instructions SHOULD work with both
  (`docker/test-server.sh` picks Podman when it is installed). Without
  the dockerfile, the plain command is:

  ```sh
  podman run -d --name mssql2025 --platform linux/amd64 \
    -e ACCEPT_EULA=Y -e 'MSSQL_SA_PASSWORD=<YourStrong@Passw0rd>' \
    -p 127.0.0.1:1435:1433 mcr.microsoft.com/mssql/server:2025-CU11-ubuntu-24.04
  ```

- **SS25-5. Never disturb another server.** A developer machine may
  already run other SQL Server containers. Tests MUST NOT stop, remove or
  reconfigure a container they didn't start. If startup fails,
  `docker/test-server.sh` MUST clean up only the container ID created by
  that invocation and its anonymous volumes. An explicit `down` MUST use
  the ID whose ownership was checked. To run 2025 next to one,
  map a free host port (1435 above) and point
  `MSSQL_TEST_CONNECTION_STRING` at it, for example
  `server=tcp:localhost,1435;user=SA;password=<YourStrong@Passw0rd>;TrustServerCertificate=true`.
- **SS25-6. Wait for readiness.** The port opens before the server
  accepts logins. Tests MUST wait for the log line
  `SQL Server is now ready for client connections`. On images with
  `sqlcmd`, the CI jobs and `docker/test-server.sh` MUST then wait for
  `SELECT 1` to succeed with the test login. See
  [check-login.sh](../../docker/check-login.sh).
- **SS25-7. x86_64 only; emulate with Rosetta, not QEMU.** The image is
  `linux/amd64` only. On an arm64 host (Apple silicon), it SHOULD run
  under Rosetta (Podman: `podman machine init --rosetta` on the
  `applehv` provider; Docker Desktop: "Use Rosetta for x86_64/amd64
  emulation"). SQL Server crashed under QEMU on this project's arm64
  host (tasks.md #413). If it won't run locally, the verification MUST
  happen on an x86_64 machine or in CI instead. It MUST NOT be claimed
  from an inspection alone.
- **SS25-8. CI covers it.** The `cargo-test-linux` job's `database`
  matrix in `.github/workflows/test.yml` MUST include `2025` once the
  image is in `docker-compose.yml`, so every pull request runs the live
  suite against it.
- **SS25-9. A verification names its build.** A note that something was
  "verified live on SQL Server 2025" MUST name the CU, taken from
  `SELECT @@VERSION` on the server used (for example "SQL Server 2025
  CU11"). Tests that need 2025-only features MUST check the server
  version. They MUST be ignored with a reason by default. CI MUST select
  them explicitly on 2025. Running them explicitly on an earlier server
  MUST fail so an unsupported server cannot count as coverage.
- **SS25-10. Test credentials only.** The SA password is the fixed test
  value used everywhere else in this repo. A real password, connection
  string or license key MUST NOT be committed.

## Conformance on 2026-11-30

- Conforms: SS25-1, SS25-4, SS25-5, SS25-6 and SS25-10 describe the
  existing practice for 2017 to 2022. The tag list confirms
  `2025-CU11-ubuntu-24.04` (and `-ubuntu-22.04`) exist, so SS25-2 can be
  met.
- Conforms: SS25-3. `docker/docker-mssql-2025.dockerfile` pins
  `2025-CU11-ubuntu-24.04`, `docker-compose.yml` has `mssql-2025`, and
  `docker/test-server.sh` builds and runs `mssql-*` images as
  `linux/amd64` (`IMAGE=mssql-2025 NAME=mssql-test-2025 PORT=1435
  ./docker/test-server.sh up` runs it beside another server).
- Conforms: SS25-8. `cargo-test-linux` runs `2025` across all seven
  feature sets. The jobs were `continue-on-error` until #472 landed; since
  2026-12-08 they block like the rest. All seven passed on PR #34 before
  that.
- Gaps:
  - SS25-7 and SS25-9: no 2025 run has been made yet. On this
    project's Apple silicon host (Podman 6.2.1, `applehv` machine with
    Rosetta), `2025-CU11-ubuntu-24.04` exits with code 133 a few seconds
    after start, on a Rosetta assertion
    (`x86_avx_state_ptr->xsave_header.xfeatures == kSupportedXFeatureBits`,
    `ThreadContextSignals.cpp:414`). SQL Server 2022 runs on the same
    machine. So the 2025 run has to happen on x86_64, which SS25-8's CI
    entry provides. That blocks plan.md's 4.0 item 4 (#472).
  - Diagnosis (macOS 27.2.1, M4 Max): the crash comes before SQL Server
    writes its first log line. `strace` shows SQLPAL taking a `SIGSEGV`
    (`SEGV_ACCERR`, its emulation of Windows access-violation handling)
    and returning from the handler with a changed AVX state header in the
    signal frame. Rosetta's `rt_sigreturn` asserts that header is
    unchanged and traps (`SIGTRAP`, exit 133). Rosetta reports `avx` and
    `avx2` but not `xsave` in `/proc/cpuinfo`. 2022's SQLPAL doesn't
    touch the header, so it runs. This is a Rosetta limitation, not
    something the crate or the image setup can fix: Podman closed it as
    not planned (containers/podman#28184), Microsoft lists it in
    microsoft/mssql-docker#943 and #955 and doesn't support emulation.
    OrbStack is reported to run 2025, but this project doesn't use it.
- `CONTRIBUTING.md`'s "Running the tests" doesn't mention 2025 yet.

## Conformance on 2026-12-08

- Conforms: SS25-9. The live runs name their build: SQL Server 2025
  CU11 (17.0.5065.9). `tests/json_vector.rs` checks
  `ProductMajorVersion`. As of 2026-12-27, select these tests with
  `cargo test --test main -- --ignored json_vector::`. A server below
  version 17 fails that explicit run.
- SS25-7: met another way. The Linux image still can't run under Rosetta
  here, so local runs use SQL Server 2025 CU11 for Windows in a Windows
  Server 2025 VM under QEMU, provisioned by
  `bin/install-windows-server-2025-evaluation-x64-sql-server-with-macos-qemu.sh`.
  That is the Windows build of the same CU, not the image SS25-1 names,
  so CI's Linux image remains the check of record.
- #472 landed: the full live suite passed against that VM (959 passed;
  the 4 `custom-cert` failures needed the repo CA's server certificate).
- Since then the provisioning script gives the VM a 397-day certificate
  from the repo's test CA (`docker/certs`) and writes
  `MSSQL_TEST_STRICT_CONNECTION_STRING` to `test.env`. The full live suite
  now passes on every TLS backend with no failures (native-tls 973,
  rustls 993, vendored-openssl 973), including `custom-cert` and the
  TDS 8.0 Strict login (`tests/strict.rs`).
- Found while doing it, and recorded in the CHANGELOG:
  - The server sends `json` as UTF-8 when UTF8_SUPPORT was negotiated
    and as UTF-16 otherwise.
  - It can hand a session the `json` column type cached by a session
    that negotiated JSONSUPPORT. Reproduced with a temporary table.
  - It rejects the `json` type in bulk-load COLMETADATA
    (error 4816).
  - Sent as text, a `vector` parameter needs a `CAST` in vector
    functions (error 8116).

## Verification on 2026-12-28

SQL Server 2022 CU28-GDR (16.0.4335.5) refused a login with error 18456
after the readiness message on a fresh Podman start. With the SS25-6
query check, both reuse and a fresh start succeeded and an immediate
`SELECT @@VERSION` worked. The recording engine exercised a failed
first query and a successful retry. The three CI wait loops passed the
same simulation locally.
