#!/usr/bin/env bash
# Traces of the python steps of docs_lock and content_state_lint in a guest, and what speculation would have made of them.
#   T1  `AzCI trace record --overhead`: each step once without and once with Wasmer's syscall trace, one after the other on the
#       files the earlier steps left
#   T2  `AzCI trace replay`: the offline schedules of the record
#   T3  `AzCI split --speculate` on the same steps: the real wall of the mode, to hold against the replay
#   bash libs/azci/analysis/trace_py.sh <AzCI> [more jobs of rust.yml...]
# One line for each thing, starting with T. Everything is written below the runner's own folder or target/out. CI runners only.
set -u
AZCI=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
shift
JOBS="docs_lock content_state_lint${*:+ $*}"
FILE=.github/workflows/rust.yml
W="${RUNNER_TEMP:-$HOME}/azci-trace"
EX=azci-export
mkdir -p "$W/nomaster" target/out
[ -e "$W/home" ] && { echo "T refuses: $W/home exists"; exit 1; }
echo '{"format":1,"tools":[],"tables":{}}' > "$W/nomaster/index.json"
export AZCI_HOME="$W/home" AZLIN_CI_RUNS="$W/runs" AZCI_MASTER_URL="$W/nomaster"

args=()
for j in $JOBS; do args+=(--job "$j"); done
"$AZCI" export "$FILE" --dir "$EX" "${args[@]}" || exit 1
: > "$W/steps.txt"
for j in $JOBS; do
  for f in $(ls "$EX" | grep -E "^${j}\.[0-9]+\.sh$" | sort -t. -k2 -n); do
    echo "bash $EX/$f" >> "$W/steps.txt"
  done
done
cp "$W/steps.txt" "$EX/trace-steps.txt"
git add -f "$EX" > /dev/null 2>&1
echo "T steps: $(wc -l < "$W/steps.txt") of the jobs $JOBS"
echo "T machine: $(nproc) cpus $(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2 | sed 's/^ //') $(free -m | awk '/Mem:/ {print $2}') MB"

OUT=target/out/trace-py
start=$(date +%s.%N)
"$AZCI" trace record "$EX/trace-steps.txt" --out "$OUT" --use python/python --overhead > "$W/record.log" 2>&1
echo "T1 record exit=$? wall=$(awk -v a="$start" -v b="$(date +%s.%N)" 'BEGIN { printf "%.1f", b - a }')"
cut -c1-220 "$W/record.log" | sed 's/^/T1 /'
du -sk "$W/home" 2> /dev/null | awk '{printf "T1 store %d MB\n", $1 / 1024}'

"$AZCI" trace replay "$OUT" 2>&1 | cut -c1-220 | sed 's/^/T2 /'
"$AZCI" trace replay "$OUT" --json > target/out/trace-py-replay.json 2>&1
echo "T2b the same record, the paths of __pycache__ ignored (a cache python writes and reads is not a dependency)"
"$AZCI" trace replay "$OUT" --ignore __pycache__ 2>&1 | cut -c1-220 | sed 's/^/T2b /'
"$AZCI" trace replay "$OUT" --ignore __pycache__ --json > target/out/trace-py-replay-ignore.json 2>&1
echo "T4 the steps read from their scripts alone (nothing run), against the trace of the same steps"
"$AZCI" trace static "$EX/trace-steps.txt" --times "$OUT" -j 12 2>&1 | cut -c1-220 | sed 's/^/T4 /'
"$AZCI" trace static "$EX/trace-steps.txt" --times "$OUT" -j 12 --json > target/out/trace-py-static.json 2>&1
cp "$OUT/trace.json" target/out/trace-py.json 2> /dev/null
ls -l "$OUT/trace.json" 2> /dev/null | awk '{print "T2 record bytes " $5}'

# the real mode on the same steps, with 12, 4 and 2 steps at a time
for n in 12 4 2; do
  git checkout -q -- . 2> /dev/null
  git add -f "$EX" > /dev/null 2>&1
  start=$(date +%s.%N)
  "$AZCI" split --speculate "$EX/trace-steps.txt" -j "$n" --use python/python > "$W/speculate-$n.log" 2>&1
  echo "T3 speculate -j $n exit=$? wall=$(awk -v a="$start" -v b="$(date +%s.%N)" 'BEGIN { printf "%.1f", b - a }')"
  cut -c1-220 "$W/speculate-$n.log" | tail -n 8 | sed "s/^/T3 -j $n /"
  cp "$W/speculate-$n.log" "target/out/trace-py-speculate-$n.log"
done
