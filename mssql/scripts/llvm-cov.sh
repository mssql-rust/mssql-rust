#!/bin/sh
# Offline test coverage with cargo-llvm-cov (`cargo install cargo-llvm-cov`;
# needs the llvm-tools-preview rustup component). Run from mssql/:
#
#   sh scripts/llvm-cov.sh                 # offline (this script)
#   MSSQL_TEST_CONNECTION_STRING=... \
#     sh scripts/llvm-cov-live.sh          # + the live suite
#
# Offline covers the library's unit tests plus tests/tls_local.rs (a local
# rustls server). The live profile also runs database tests.
#
# Reports land in target/llvm-cov/ (html/index.html, lcov.info).
set -eu
cd "$(dirname "$0")/.."
. scripts/llvm-cov-prepare.sh

OUT=target/llvm-cov

cargo llvm-cov --no-report --no-default-features \
  --features "rustls tds73 rust_decimal bigdecimal time jiff sql-browser-tokio sql-browser-smol serde" \
  --lib
# The offline integration tests: tests/tls_local.rs, a module of tests/main.rs.
cargo llvm-cov --no-report --no-default-features \
  --features "rustls tds73 rust_decimal bigdecimal time jiff sql-browser-tokio sql-browser-smol serde" \
  --test main -- tls_local::
sh scripts/llvm-cov-report.sh "$OUT"
