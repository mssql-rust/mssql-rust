#!/bin/sh
set -eu

report="${1:-target/llvm-cov-live/lcov.info}"

# Functions are counted per source function, as `cargo llvm-cov report`'s
# "Functions" column counts them: lcov lists each generic instantiation and
# closure as its own FN/FNDA record, so counting those records directly
# reports instantiations the build never needed as uncovered functions
# (60% instead of 97%). A function is covered when any of its
# instantiations ran.
#
# Only production code counts: test modules inside src/ are nearly always
# covered and would raise both figures. Match rustfmt item boundaries at
# the original indentation, including methods and multiline cfg(all(test, ...)).
awk -F '[:,]' '
  function mark_tests(path,    line, number, inside, indent, pending, item) {
    if (path in marked) return
    marked[path] = 1
    while ((getline line < path) > 0) {
      number += 1
      if (!inside) {
        if (line ~ /^[ ]*#\[cfg\((all\()?test[,)]/ || (pending && line ~ /^ +test,/)) {
          inside = 1
          if (!pending) indent = substr(line, 1, index(line, "#") - 1)
        }
        pending = line ~ /^[ ]*#\[cfg\(all\($/
        if (pending) indent = substr(line, 1, index(line, "#") - 1)
      }
      if (inside) {
        test[path SUBSEP number] = 1
        item = substr(line, length(indent) + 1)
        if (line == indent "}" || item ~ /^(pub(\([a-z]+\))? )?(mod|use) .*;$/) inside = 0
      }
    }
    if (inside) {
      print "coverage: unterminated test item in " path > "/dev/stderr"
      failed = 1
      exit 1
    }
    if (number == 0) {
      print "coverage: cannot read " path " (run this from mssql/)" > "/dev/stderr"
      failed = 1
      exit 1
    }
    close(path)
  }
  # Relative to mssql/, and each line and function once: a compiler cache can
  # build the library and its tests under different prefixes, which lists
  # every file twice.
  /^SF:/ {
    file = substr($0, 4)
    sub(/^.*\/src\//, "src/", file)
    mark_tests(file)
  }
  /^DA:/ {
    if ((file SUBSEP $2) in test) next
    line_key = file SUBSEP $2
    if (!(line_key in line_seen)) { line_seen[line_key] = 1; line_total += 1 }
    if (($3 + 0) > 0 && !(line_key in line_hit)) { line_hit[line_key] = 1; line_covered += 1 }
  }
  /^FN:/ { start[file SUBSEP $3] = $2 }
  /^FNDA:/ {
    key = file SUBSEP start[file SUBSEP $3]
    if (key in test) next
    if (!(key in seen)) { seen[key] = 1; function_total += 1 }
    if (($2 + 0) > 0 && !(key in hit)) { hit[key] = 1; function_covered += 1 }
  }
  END {
    if (failed) exit 1
    if (line_total == 0 || function_total == 0) {
      print "coverage: no DA or FNDA records found" > "/dev/stderr"
      exit 1
    }

    line_percentage = line_covered * 100 / line_total
    function_percentage = function_covered * 100 / function_total
    printf "line coverage: %d/%d (%.2f%%)\n", line_covered, line_total, line_percentage
    printf "function coverage: %d/%d (%.2f%%)\n", function_covered, function_total, function_percentage

    # Compare counts directly so display rounding cannot turn a miss into a pass.
    if (line_covered * 100 < line_total * 99) exit 1
    if (function_covered * 100 < function_total * 99) exit 1
  }
' "$report"
