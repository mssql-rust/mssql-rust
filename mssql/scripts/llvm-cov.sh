#!/bin/sh
# Offline test coverage with cargo-llvm-cov (`cargo install cargo-llvm-cov`;
# needs the llvm-tools-preview rustup component). Run from mssql/:
#
#   sh scripts/llvm-cov.sh                 # offline (this script)
#   MSSQL_TEST_CONNECTION_STRING=... \
#     sh scripts/llvm-cov-live.sh          # + the live suite
#
# Offline covers the library's unit tests plus tests/tls_local.rs (a local
# rustls server). Every other integration test needs a SQL Server.
#
# Reports land in target/llvm-cov/ (html/index.html, lcov.info).
set -eu
cd "$(dirname "$0")/.."
. scripts/llvm-cov-prepare.sh

# This profile deliberately selects rustls and direct TCP. Source for the two
# mutually-exclusive TLS backends, SQL Browser transports, and SSPI tokens is
# verified in their own feature-matrix jobs and cannot execute in this build.
# Declarative macro definitions (src/macros.rs) are counted separately from
# their expanded, tested implementations by LLVM source mapping.
# `target/` is excluded so the target/package/ copies from `cargo publish`
# don't count as uncovered code.
IGNORE='/\.cargo/registry/|/rustc/|(^|/)(benches|examples|runtimes-macro|tests|target)/|src/client/tls_stream/(native_tls_stream|opentls_tls_stream)\.rs|src/sql_browser/(smol|tokio)\.rs|src/tds/codec/token/token_sspi\.rs|src/macros\.rs'
OUT=target/llvm-cov

cargo llvm-cov --no-report --no-default-features \
  --features "rustls tds73 rust_decimal bigdecimal time jiff sql-browser-tokio sql-browser-smol serde" \
  --lib --ignore-filename-regex "$IGNORE"
# The offline integration tests: tests/tls_local.rs, a module of tests/main.rs.
cargo llvm-cov --no-report --no-default-features \
  --features "rustls tds73 rust_decimal bigdecimal time jiff sql-browser-tokio sql-browser-smol serde" \
  --test main --ignore-filename-regex "$IGNORE" -- tls_local::
cargo llvm-cov report --ignore-filename-regex "$IGNORE" --html --output-dir "$OUT"
cargo llvm-cov report --ignore-filename-regex "$IGNORE" --lcov --output-path "$OUT/lcov.info"
cargo llvm-cov report --ignore-filename-regex "$IGNORE"
