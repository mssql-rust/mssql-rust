#!/bin/sh
# LLVM reports profile mismatches even for excluded dependencies. -dump
# names them. Fail closed on any unaccounted record or output format change.
set -eu
awk '
  /functions? have mismatched data/ {
    for (i=1; i<=NF; i++) if ($i ~ /^functions?$/) expected += $(i-1)
  }
  # Any other warning may be a reworded form of the two records read here.
  /^warning:/ && !/functions? have mismatched data/ {
    print > "/dev/stderr"
    bad=1
  }
  # Every complete report ends in this row; without it nothing was checked.
  /^TOTAL / { total=1 }
  /^hash-mismatch:/ {
    print > "/dev/stderr"
    seen++
    if ($0 !~ /_5tokio4sync4mpsc5block(11start_index|6offset)\047 with hash = 0x0$/) bad=1
  }
  END {
    if (bad || !total || seen != expected) {
      print "coverage: unreviewed LLVM mismatch, inspect the report dump" > "/dev/stderr"
      exit 1
    }
  }
' "$1"
