#!/bin/sh
# Test coverage with cargo-llvm-cov including the live suite (`cargo install
# cargo-llvm-cov`; needs the llvm-tools-preview rustup component). Run from mssql/:
#
#   MSSQL_TEST_CONNECTION_STRING=... sh scripts/llvm-cov-live.sh
#
# Everything: unit tests and every integration test, against a live server
# (e.g. `./docker/test-server.sh up`). See scripts/llvm-cov.sh for offline coverage.
#
# Reports land in target/llvm-cov-live/ (html/index.html, lcov.info).
# Gate afterwards with: sh scripts/check-coverage.sh target/llvm-cov-live/lcov.info
set -eu
cd "$(dirname "$0")/.."
. scripts/llvm-cov-prepare.sh

# This profile deliberately selects rustls and direct TCP. Source for the two
# mutually-exclusive TLS backends and SQL Browser transports is verified in
# their own feature-matrix jobs and cannot execute in this build.
# (The old tarpaulin feature-matrix merge for cfg-disabled lines is not needed:
# LLVM source-based coverage does not count cfg-disabled code.)
IGNORE='/\.cargo/registry/|/rustc/|(^|/)(benches|examples|runtimes-macro|tests|target)/|src/client/tls_stream/(native_tls_stream|opentls_tls_stream)\.rs|src/sql_browser/(smol|tokio)\.rs|src/tds/codec/token/token_sspi\.rs|src/macros\.rs'
OUT=target/llvm-cov-live

cargo llvm-cov --no-report --no-default-features \
  --features "rustls tds73 rust_decimal bigdecimal time jiff sql-browser-tokio sql-browser-smol serde" \
  --lib --tests --ignore-filename-regex "$IGNORE"
cargo llvm-cov report --ignore-filename-regex "$IGNORE" --html --output-dir "$OUT"
cargo llvm-cov report --ignore-filename-regex "$IGNORE" --lcov --output-path "$OUT/lcov.info"
cargo llvm-cov report --ignore-filename-regex "$IGNORE"
