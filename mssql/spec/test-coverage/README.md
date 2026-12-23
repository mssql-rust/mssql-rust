# Test coverage

What the coverage figures mean, and how to measure them so that they can be
trusted.

The key words MUST, MUST NOT, SHOULD and MAY follow RFC 2119 and RFC 8174.
Requirements are cited by ID (for example `COV-1`).

## Requirements

- **COV-1. Start clean.** Every coverage script MUST remove earlier coverage
  binaries and profiles before it runs.
- **COV-2. Count production code.** The gate MUST measure production lines and
  functions. Test modules inside `src/` MUST NOT count.
- **COV-3. Target 99%.** The target is 99% of production lines and functions.
  The gate MUST NOT go down. It SHOULD be raised as coverage improves, until it
  reaches the target.
- **COV-4. Name what is left out.** Each excluded file MUST be listed with the
  CI job that runs it, or marked as not run anywhere.
- **COV-5. Cover SQL Server 2025 types.** The measured run MUST include a
  server that supports native `json` and `vector`.
- **COV-6. Percentages aren't enough.** Code that handles cancellation or
  encodes values MUST also meet `CANCEL-7` and `BULK-7`.
- **COV-7. Fail early on missing tools.** A coverage script MUST check that
  `llvm-profdata` and `llvm-cov` can run before it starts the tests.

## Conformance on 2026-12-22

Measured on SQL Server 2022 with rustls, from clean data, production code only:
97.26% of lines and 95.60% of functions.

- COV-1, COV-2, COV-7: conform. `scripts/llvm-cov-prepare.sh` cleans and checks
  the tools; `scripts/check-coverage.sh` leaves out test modules.
- COV-3: **not reached.** The gate stays above 95% for both, now of production
  code.
- COV-4: **partly.** The scripts list the excluded files, but not the job that
  runs each.
- COV-5: **doesn't conform.** No measured run uses SQL Server 2025.
- COV-6: conforms for cancellation; bulk insert as far as `BULK-7` does.

Evidence: [audit of 2026-12-22](../../../docs/audits/2026-12-22.md), A-7.
