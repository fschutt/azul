#!/usr/bin/env bash
# syscall-profile.sh: where the time of one guest system call goes, for the groups of sys.c that stay slow (clock, thread, open, stat, create).
#   scripts/remote.sh run <branch> <runner> 'PERF_RUN=<engine-build run> bash libs/azci-tools/wasmer-perf/syscall-profile.sh' --lineage wperf-sysprof --artifacts $'azci-out/wasmer-perf/*'
#   Arm: ubuntu-24.04-arm with the perf engine of the Arm engine-build (49294393705).
# CASES (default "clock thread open stat create"), ROUNDS (3), PERF_HZ (4999).
# Per case: the ns per call of sys.c native and in the guest (Cranelift of the perf engine, warm cache), then a perf record with call graphs of the guest run:
# the share of every group (perf-classify.py), the top frames and the top folded stacks (perf-fold.py, text only).
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
set -uo pipefail
. "$HERE/common.sh"
wp_setup sysprof
: "${PERF_RUN:?PERF_RUN, an engine-build run}"
CASES="${CASES:-clock thread open stat create}"; ROUNDS="${ROUNDS:-3}"
wp_tools_branch || { echo "RESULT | sysprof | blocked | no tools branch"; exit 0; }
wp_engine "$PERF_RUN" "$T/perfeng" || { echo "RESULT | sysprof | blocked | no perf engine"; exit 0; }
ENGINE_PERF="$WP_ENGINE_FILE"
unset GH_TOKEN GITHUB_TOKEN
sudo apt-get update -qq >/dev/null 2>&1
sudo apt-get install -y -qq clang time >/dev/null 2>&1
wp_wasixcc || { echo "RESULT | sysprof | blocked | no wasixcc"; exit 0; }
export WASIXCC_WASM_EXCEPTIONS=no
P="$HERE/progs"; B="$T/build"; mkdir -p "$B"
clang -O2 -ffp-contract=off -pthread "$P/sys.c" -o "$B/sys-native" 2>"$B/e1.txt" || head -n5 "$B/e1.txt"
for f in "-pthread" ""; do
  if wasixcc -O2 -ffp-contract=off -g $f "$P/sys.c" -o "$B/sys.wasm" 2>"$B/e2.txt"; then echo "RESULT | build | sys.wasm | flags '$f'"; break; else head -n8 "$B/e2.txt"; fi
done
[ -f "$B/sys.wasm" ] || { echo "RESULT | sysprof | blocked | sys.wasm did not build"; exit 0; }
wp_perf_tools
PROFDIR="$OUTD/profile"; mkdir -p "$PROFDIR"
WORK="$T/work"; mkdir -p "$WORK"; PH="$T/home-prof"; mkdir -p "$PH"
runwasm() { # <args of sys.wasm>...
  WASMER_DIR="$PH" WASMER_CACHE_DIR="$PH/cache" "$ENGINE_PERF" run --cranelift --volume "$WORK:/work" --env WORKDIR=/work "$B/sys.wasm" -- "$@"
}
runwasm getpid > /dev/null 2>&1
prof() { # prof <label> <command...>
  local label="$1"; shift
  local data="$T/perf-$label.data"
  WASMER_DIR="$PH" WASMER_CACHE_DIR="$PH/cache" "$PERF" record -F "${PERF_HZ:-4999}" --call-graph fp -o "$data" -- "$@" > "$T/log/perf-$label.out" 2>&1
  echo "RESULT | profile | $label | perf exit $? | $("$PERF" report -i "$data" --stdio -g none --sort dso 2>/dev/null | grep -E '^# Samples' | head -n1)"
  "$PERF" report -i "$data" --stdio -g none --no-children --sort dso,sym -F overhead,dso,sym 2>/dev/null | grep -v -E '^#|^$' > "$PROFDIR/$label.report.txt"
  echo "--- profile $label: groups"
  python3 -I "$HERE/perf-classify.py" "$PROFDIR/$label.report.txt" 6 | cut -c1-170
  "$PERF" script -i "$data" -F comm,tid,ip,sym,dso 2>/dev/null > "$T/perf-$label.script"
  echo "--- profile $label: top frames and folded stacks"
  python3 -I "$HERE/perf-fold.py" "$T/perf-$label.script" "$PROFDIR/$label.folded.txt" 40 | cut -c1-230
}
for case in $CASES; do
  echo "=================== case $case"
  for r in $(seq 1 "$ROUNDS"); do
    WORKDIR="$WORK" CHILD="$WORK/child-native" "$B/sys-native" "$case" | sed "s/^S /RESULT | sys | native | round $r | /"
    runwasm "$case" | sed "s/^S /RESULT | sys | guest cranelift | round $r | /"
  done
  prof "sys-$case" "$ENGINE_PERF" run --cranelift --profiler perfmap --volume "$WORK:/work" --env WORKDIR=/work --env CHILD=/work/child.wasm "$B/sys.wasm" -- "$case"
done
echo "RESULT | sysprof | done | $((SECONDS - START)) s"
