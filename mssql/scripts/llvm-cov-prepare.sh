# Sourced by llvm-cov.sh and llvm-cov-live.sh, before any test runs.
# shellcheck shell=sh

# cargo-llvm-cov takes llvm-profdata and llvm-cov from the active rustc's
# sysroot. Homebrew's Rust has neither, and without this check that shows only
# in the report step, after every test has run.
if [ -z "${LLVM_PROFDATA:-}" ] || [ -z "${LLVM_COV:-}" ]; then
  host="$(rustc -vV | sed -n 's/^host: //p')"
  tools="$(rustc --print sysroot)/lib/rustlib/$host/bin"
  for tool in llvm-profdata llvm-cov; do
    if ! "$tools/$tool" --version >/dev/null 2>&1; then
      echo "coverage: $tools/$tool doesn't run." >&2
      echo "Put rustup's rustc first on PATH and run: rustup component add llvm-tools-preview" >&2
      exit 1
    fi
  done
fi

# Earlier runs leave test binaries and profiles behind, and the report merges
# whatever it finds.
cargo llvm-cov clean --workspace
