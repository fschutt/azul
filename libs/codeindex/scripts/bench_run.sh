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
if [ "${BENCH_RUST:-1}" = 1 ]; then
  step scan_azul_rust timed "$BIN/bench" --root "$TREE" --threads 1,2,4,8 --reps 5 --cut
  step index_azul_rust timed "$BIN/bench" --root "$TREE" --index --threads 4 --reps 5 --queries 3000
  step syn_azul_rust timed "$BIN/bench_syn" --root "$TREE" --threads 1,2,4,8 --reps 3 --cut
fi

# Go: the scanner against go/parser on big trees. The trees are cloned next to the checkout.
if [ "${BENCH_GO:-1}" = 1 ]; then
  WORK="${RUNNER_TEMP:-/tmp}/codeindex-go"
  mkdir -p "$WORK"
  if [ "$(uname)" = Darwin ]; then step go_install bash -c 'command -v go >/dev/null || brew install go'; fi
  step go_version go version
  step goast_build bash -c "cd examples/azul-codeindex/scripts/goast && go build -o '$WORK/goast' ."
  for repo in kubernetes/kubernetes etcd-io/etcd; do
    name="$(basename "$repo")"
    step "clone_$name" bash -c "[ -d '$WORK/$name' ] || git clone -q --depth 1 https://github.com/$repo '$WORK/$name'"
    for j in 1 2 4 8; do
      step "goparser_${name}_j$j" "$WORK/goast" -root "$WORK/$name" -j "$j" $( [ "$j" = 4 ] && echo "-dump $WORK/$name.oracle" )
    done
    step "index_go_$name" timed "$BIN/bench" --root "$WORK/$name" --ext go --index --threads 4 --reps 5 --queries 3000
    step "scan_go_$name" timed "$BIN/bench" --root "$WORK/$name" --ext go --threads 1,2,4,8 --reps 5 --go-oracle "$WORK/$name.oracle"
  done
fi
