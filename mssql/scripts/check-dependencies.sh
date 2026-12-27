#!/bin/sh
# Check the entire resolved production graph, including target-specific
# crates. A new provider need not have a recognizable name or category.
set -eu
cd "$(dirname "$0")/.."
tmp=$(mktemp -d "${TMPDIR:-/tmp}/mssql-deps.XXXXXX")
trap 'rm -rf "$tmp"' EXIT INT TERM
export LC_ALL=C
cargo tree --all-features --target all --edges normal,build --prefix none >"$tmp/tree"
awk '{print $1}' "$tmp/tree" >"$tmp/names"
sort -u "$tmp/names" >"$tmp/actual"
awk 'NF && !/^#/ {print $1}' scripts/dependency-inventory.txt >"$tmp/reviewed"
sort -u "$tmp/reviewed" >"$tmp/known"
comm -23 "$tmp/actual" "$tmp/known" >"$tmp/new"
if [ -s "$tmp/new" ]; then
  echo 'Review these packages for the cryptography inventory before adding them to scripts/dependency-inventory.txt' >&2
  cat "$tmp/new" >&2
  exit 1
fi
