#!/bin/sh
set -eu

report="${1:-target/llvm-cov-live/lcov.info}"

# Functions are counted per source function, as `cargo llvm-cov report`'s
# "Functions" column counts them: lcov lists each generic instantiation and
# closure as its own FN/FNDA record, so counting those records directly
# reports instantiations the build never needed as uncovered functions
# (60% instead of 97%). A function is covered when any of its
# instantiations ran.
awk -F '[:,]' '
  /^SF:/ { file = substr($0, 4) }
  /^DA:/ {
    line_total += 1
    if (($3 + 0) > 0) line_covered += 1
  }
  /^FN:/ { start[file SUBSEP $3] = $2 }
  /^FNDA:/ {
    key = file SUBSEP start[file SUBSEP $3]
    if (!(key in seen)) { seen[key] = 1; function_total += 1 }
    if (($2 + 0) > 0 && !(key in hit)) { hit[key] = 1; function_covered += 1 }
  }
  END {
    if (line_total == 0 || function_total == 0) {
      print "coverage: no DA or FNDA records found" > "/dev/stderr"
      exit 1
    }

    line_percentage = line_covered * 100 / line_total
    function_percentage = function_covered * 100 / function_total
    printf "line coverage: %d/%d (%.2f%%)\n", line_covered, line_total, line_percentage
    printf "function coverage: %d/%d (%.2f%%)\n", function_covered, function_total, function_percentage

    # Both gates are strictly greater than 95%, not greater-than-or-equal.
    if (line_covered * 100 <= line_total * 95) exit 1
    if (function_covered * 100 <= function_total * 95) exit 1
  }
' "$report"
