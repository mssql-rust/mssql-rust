#!/bin/sh
# Test coverage with cargo-llvm-cov including the live suite (`cargo install
# cargo-llvm-cov`; needs the llvm-tools-preview rustup component). Run from mssql/:
#
#   MSSQL_TEST_CONNECTION_STRING=... sh scripts/llvm-cov-live.sh
#
# Unit tests and live integration tests. Set MSSQL_REQUIRE_NATIVE_TYPES=1
# to include the SQL Server 2025 cases. Strict is a separate opt-in test.
# Start a server first (e.g. `./docker/test-server.sh up`). See scripts/llvm-cov.sh for offline coverage.
#
# Reports land in target/llvm-cov-live/ (html/index.html, lcov.info).
# Gate afterwards with: sh scripts/check-coverage.sh target/llvm-cov-live/lcov.info
set -eu
cd "$(dirname "$0")/.."
. scripts/llvm-cov-prepare.sh

OUT=target/llvm-cov-live

cargo llvm-cov --no-report --no-default-features \
  --features "rustls tds73 rust_decimal bigdecimal time jiff sql-browser-tokio sql-browser-smol serde" \
  --lib --tests
if [ "${MSSQL_REQUIRE_NATIVE_TYPES:-0}" = 1 ]; then
  cargo llvm-cov --no-report --no-default-features \
    --features "rustls tds73 rust_decimal bigdecimal time jiff sql-browser-tokio sql-browser-smol serde" \
    --test main -- --ignored json_vector::
fi
sh scripts/llvm-cov-report.sh "$OUT"
