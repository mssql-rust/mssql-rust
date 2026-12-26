# Sourced by llvm-cov.sh and llvm-cov-live.sh, before any test runs.
# shellcheck shell=sh

# Prefer rustup over Homebrew Rust so llvm-profdata and llvm-cov come from the
# pinned toolchain's sysroot without shadowing test PATH fixtures.
cargo_bin="${CARGO_HOME:-${HOME:-}/.cargo}/bin"
rustc_path="$(command -v rustc 2>/dev/null || true)"
cargo_path="$(command -v cargo 2>/dev/null || true)"
case "$rustc_path:$cargo_path" in
  /opt/homebrew/* | /usr/local/* | /home/linuxbrew/* | *:/opt/homebrew/* | *:/usr/local/* | *:/home/linuxbrew/*)
    if [ -x "$cargo_bin/rustup" ] && [ -x "$cargo_bin/rustc" ]; then
      PATH="$cargo_bin:$PATH"
      export PATH
    fi
    ;;
esac

# cargo-llvm-cov takes llvm-profdata and llvm-cov from the active rustc's
# sysroot. Homebrew's Rust has neither, and without this check that shows only
# in the report step, after every test has run.
if [ -z "${LLVM_PROFDATA:-}" ] || [ -z "${LLVM_COV:-}" ]; then
  host="$(rustc -vV | sed -n 's/^host: //p')"
  tools="$(rustc --print sysroot)/lib/rustlib/$host/bin"
fi
for tool in "${LLVM_PROFDATA:-$tools/llvm-profdata}" "${LLVM_COV:-$tools/llvm-cov}"; do
  if ! "$tool" --version >/dev/null 2>&1; then
    echo "coverage: $tool doesn't run." >&2
    echo "Check LLVM_PROFDATA and LLVM_COV or put rustup first on PATH and run: rustup component add llvm-tools-preview" >&2
    exit 1
  fi
done

# Compiler caches can remap source paths to /src, leaving HTML with
# missing source files. Empty overrides also disable Cargo config wrappers.
export RUSTC_WRAPPER="" RUSTC_WORKSPACE_WRAPPER=""

# Earlier runs leave test binaries and profiles behind, and the report merges
# whatever it finds.
cargo llvm-cov clean --workspace
