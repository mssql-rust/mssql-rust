#!/bin/sh
# The offline and live profiles have identical exclusions and diagnostics.
set -eu
OUT=$1
# This profile deliberately selects rustls and direct TCP. Source for the two
# mutually-exclusive TLS backends, SQL Browser transports, and SSPI tokens is
# verified in their own feature-matrix jobs and cannot execute in this build.
# Declarative macro definitions (src/macros.rs) are counted separately from
# their expanded, tested implementations by LLVM source mapping.
# `target/` is excluded so the target/package/ copies from `cargo publish`
# don't count as uncovered code.
IGNORE='/\.cargo/registry/|/rustc/|(^|/)(benches|examples|runtimes-macro|tests|target)/|src/client/tls_stream/(native_tls_stream|opentls_tls_stream)\.rs|src/sql_browser/(smol|tokio)\.rs|src/tds/codec/token/token_sspi\.rs|src/macros\.rs'
cargo llvm-cov report --ignore-filename-regex "$IGNORE" --html --output-dir "$OUT"
cargo llvm-cov report --ignore-filename-regex "$IGNORE" --lcov --output-path "$OUT/lcov.info"
# Serial output keeps LLVM diagnostic records intact even on parallel builds.
dump="$OUT/llvm-report.log"
LLVM_COV_FLAGS="${LLVM_COV_FLAGS:-} -dump -num-threads=1" \
  cargo llvm-cov report --ignore-filename-regex "$IGNORE" >"$dump" 2>&1 || {
    tail -30 "$dump" >&2
    exit 1
  }
sed -n '/^Filename/,$p' "$dump"
sh scripts/check-coverage-mismatches.sh "$dump"
