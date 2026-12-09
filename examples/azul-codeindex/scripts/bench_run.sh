#!/usr/bin/env bash
# bench_run.sh: builds the benches of azul-codeindex and runs them on the tree this script sits in
# (the azul repository). It is run by a runner (scripts/remote.sh), never by hand on the 8 GB Mac.
# Every step prints `STEP <name> exit <code>`; read those lines, not the conclusion of the run.
#
#   bash examples/azul-codeindex/scripts/bench_run.sh [tree] 
#
# Output: lines `what=... key=value` of the bench, and the peak memory of each run.
set -u
TREE="${1:-.}"
BIN=target/release/examples
step() {
  local name="$1"; shift
  echo "=== STEP $name"
  "$@"
  local code=$?
  echo "STEP $name exit $code"
  return 0
}
# runs a command under /usr/bin/time and prints its peak resident set size in MB
timed() {
  local out; out="$(mktemp)"
  if [ "$(uname)" = Darwin ]; then
    /usr/bin/time -l "$@" 2>"$out.err" | cat
    local rc=${PIPESTATUS[0]}
    awk '/maximum resident set size/ {printf "peak_rss_mb=%.1f\n", $1/1048576}' "$out.err"
  else
    /usr/bin/time -v "$@" 2>"$out.err" | cat
    local rc=${PIPESTATUS[0]}
    awk -F': ' '/Maximum resident set size/ {printf "peak_rss_mb=%.1f\n", $2/1024}' "$out.err"
  fi
  return "$rc"
}
echo "runner: $(uname -sm) cpus=$( (nproc 2>/dev/null || sysctl -n hw.ncpu) ) mem=$( (free -m 2>/dev/null | awk '/Mem:/ {print $2 "MB"}') || true )"
step build_bench cargo build -r -p azul-codeindex --examples
step scan_azul_rust timed "$BIN/bench" --root "$TREE" --threads 1,2,4,8 --reps 5 --cut
step syn_azul_rust timed "$BIN/bench_syn" --root "$TREE" --threads 1,2,4,8 --reps 3 --cut
