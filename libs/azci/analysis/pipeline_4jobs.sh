#!/usr/bin/env bash
# The four jobs of rust.yml that need no file of another job (codegen_linux, layout_feature_check, no_std_check, test_lib_e2e_build) through
# `azci job`, on one CI runner, with the compile cache of the wrapper (RUSTC_WRAPPER=azci) empty and then filled.
#   scripts/remote.sh run <sha> ubuntu-22.04 'bash libs/azci/analysis/pipeline_4jobs.sh <label>' --artifacts $'azci-out/pipeline/*'
# CI runners only (Linux x86-64). ubuntu-22.04 is the image the jobs run on at GitHub. One PIPE line for each job and pass, and one for each step.
# The files are in azci-out/pipeline: for each pass and job the json and the text of `azci job`, the file of `time -v`, and the log of the cache.
#
# Phases (PHASES, default "P W H G A"; one that would not fit in the time left is not started, and says so):
#   P   plain: the job as GitHub runs it, steps native, no wrapper, a fresh target folder. codegen_linux is left out (P_JOBS), it takes 15 minutes
#   W   the wrapper on and its cache empty: every library crate is a miss
#   H   the same jobs again with the cache of W and a fresh target folder: the library crates are hits
#   G   the same jobs in a guest (Wasmer and the tools of a folder store), every step tried (--keep-going), a limit for each step: what stops each job
#   A   the four jobs at once, each in a checkout and a target folder of its own, the cache empty (AC) and then filled (AW): the wall of the set
# The timed reps are clean: no trace, no perf, no strace. Every number is measured on the runner that printed it, and the machine type of a runner
# changes the seconds by up to 40 percent, so compare the passes of one run with each other first.
# What differs from a job at GitHub: the toolchain and the crates are fetched before the passes (GitHub's job downloads them inside its steps),
# so the step "Install Rust" is not comparable; the steps that cache, upload or download are skipped by azci job (it says so in the step).
# RECORD=<job> adds a recorded rep of that job in the guest (phase G; the trace of the engine, summed up by libs/azci-tools/record/trace-aggregate.py into
# azci-out/pipeline/record-<job>). Not here: the Wasmer patches. STORE_RUN names the run whose folder store gives the tools of G; TOOLS_URL (for
# example https://tools.azlin.io) takes them from the store that is served instead. The guest needs a runner
# whose system runs the engine of the store: ubuntu-24.04 (ubuntu-22.04 did not: run 49382620914).
set -u
LABEL=${1:-run}
PHASES=${PHASES:-"P W H G A"}
JOBS=${JOBS:-"codegen_linux layout_feature_check no_std_check test_lib_e2e_build"}
P_JOBS=${P_JOBS:-"layout_feature_check no_std_check test_lib_e2e_build"}
STORE_RUN=${STORE_RUN:-49302738388}
HARD_S=${HARD_S:-6300}
RESERVE_S=400
FILE=.github/workflows/rust.yml
OUT=azci-out/pipeline
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$PWD"
W="${RUNNER_TEMP:-$HOME}/azci-pipe"
START=$SECONDS
mkdir -p "$OUT" "$W"
note() { echo "PIPE $*"; }
now() { date +%s.%N; }
span() { awk -v a="$1" -v b="$2" 'BEGIN { printf "%.1f", b - a }'; }
left() { echo $((HARD_S - (SECONDS - START))); }
want() { case " $PHASES " in *" $1 "*) return 0 ;; esac; return 1; }
fits() { [ "$(left)" -gt "$1" ] || { note "$2 not started: $(left) s are left of $HARD_S, it needs about $1"; return 1; }; }
# the longest a command may run: what it is given, or what is left of the time less the reserve
capfor() { local l=$(( $(left) - RESERVE_S )); [ "$l" -lt "$1" ] && echo "$l" || echo "$1"; }
free_mb() { df -m "$W" | awk 'NR==2 {print $4}'; }
export CARGO_TERM_COLOR=never NO_COLOR=1
PROFILE=e2e-dll
[ -x /usr/bin/time ] || sudo apt-get install -y -qq time > /dev/null 2>&1
TIMEV=""
[ -x /usr/bin/time ] && TIMEV="/usr/bin/time -v"
# timed <file> <command...>: the command, and in the file what `time -v` says of it and its children, when the program is there
timed() { local file=$1; shift; if [ -n "$TIMEV" ]; then $TIMEV -o "$file" "$@"; else "$@"; fi; }

note "label $LABEL, commit $(git rev-parse HEAD 2>/dev/null), phases $PHASES"
note "machine: $(uname -sm), $(nproc) cpus, $(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2 | sed 's/^ //'), $(free -m | awk '/Mem:/ {print $2}') MB, $(free_mb) MB free, $(. /etc/os-release; echo "$PRETTY_NAME")"

# ---- setup, not timed. The binary of azci is copied out of target, which every job wipes.
s=$(now)
cargo build --profile $PROFILE -p azlin-azci --no-default-features --features metrics-db > "$OUT/build.txt" 2>&1
code=$?
note "build of azci: exit $code, $(span "$s" "$(now)") s, warnings $(grep '^warning: ' "$OUT/build.txt" | grep -vc 'generated' || true), errors $(grep -c '^error' "$OUT/build.txt" || true)"
[ "$code" = 0 ] || { grep -a -m10 -e '^error' -A6 "$OUT/build.txt" | cut -c1-200; exit 1; }
AZCI="$W/azci"
cp "target/$PROFILE/azci" "$AZCI"
note "rustc $(rustc --version), cargo $(cargo --version | cut -c1-40), $(rustup --version 2>/dev/null | head -n 1), in this checkout (rust-toolchain.toml)"
s=$(now)
rustup target add aarch64-unknown-none > "$OUT/rustup-target.txt" 2>&1
note "target aarch64-unknown-none: exit $?, $(span "$s" "$(now)") s"
s=$(now)
cargo fetch --locked > "$OUT/fetch.txt" 2>&1
note "cargo fetch --locked: exit $?, $(span "$s" "$(now)") s (the crates are there before the passes, so no pass pays for a download; a job at GitHub does)"
rm -rf target

# the data folder of azci and the master of the tools are folders of this run: nothing goes to the real master
mkdir -p "$W/nomaster"
echo '{"format":1,"tools":[],"tables":{}}' > "$W/nomaster/index.json"
export AZCI_HOME="$W/home" AZLIN_CI_RUNS="$W/runs" AZCI_MASTER_URL="$W/nomaster"

# what the cost model of the planner says of the jobs: MODEL OUTPUT, kept for the calibration at the end
# the plan is made with the seconds GitHub measured for the four jobs (costs_pipeline_2026-12-14.toml), so that the cost is known, and once more with
# the lane model (--lanes builtin), whose wasm lane scales the steps that compile: that plan is what the guest pass G is compared with
"$AZCI" plan "$FILE" --json --costs "$HERE/costs_pipeline_2026-12-14.toml" > "$OUT/plan.json" 2> "$OUT/plan.err"
note "plan.json written: exit $?, $(wc -c < "$OUT/plan.json") bytes (the seconds in it are model output, not measured)"
"$AZCI" plan "$FILE" --json --costs "$HERE/costs_pipeline_2026-12-14.toml" --lanes builtin > "$OUT/plan-lanes.json" 2> "$OUT/plan-lanes.err"
note "plan-lanes.json written: exit $?, $(wc -c < "$OUT/plan-lanes.json") bytes (model output)"

count() { local n; n=$(grep -c "	$2	" "$1/events.log" 2>/dev/null); echo "${n:-0}"; }

# one <name> <job> <folder> <cache or -> <seconds> <kill by name: 1 or 0>: the job through azci, native, in the folder; the lines of its result
one() {
  local name=$1 job=$2 dir=$3 cache=$4 cap=$5 kill=$6 envs h0 m0 s code wall hits misses
  envs=(CARGO_TERM_COLOR=never)
  h0=0; m0=0; hits=-; misses=-
  if [ "$cache" != - ]; then
    envs+=(RUSTC_WRAPPER="$AZCI" AZCI_RUSTC_CACHE=1 AZCI_CACHE_DIR="$cache")
    h0=$(count "$cache" hit); m0=$(count "$cache" miss)
  fi
  s=$(now)
  ( cd "$dir" && mkdir -p azci-out && timed "$ROOT/$OUT/time-$name.txt" timeout -k 30 "$cap" env "${envs[@]}" "$AZCI" job "$FILE" "$job" --native --unknown run --json-to "azci-out/$name.json" ) > "$OUT/$name.txt" 2>&1
  code=$?
  wall=$(span "$s" "$(now)")
  if [ "$code" = 124 ] && [ "$kill" = 1 ]; then
    pkill -9 -x rustc > /dev/null 2>&1
    pkill -9 -x cargo > /dev/null 2>&1
    pkill -9 -x azci > /dev/null 2>&1
  fi
  cp "$dir/azci-out/$name.json" "$OUT/$name.json" 2>/dev/null
  if [ "$cache" != - ]; then
    hits=$(( $(count "$cache" hit) - h0 ))
    misses=$(( $(count "$cache" miss) - m0 ))
  fi
  python3 -I "$HERE/pipeline_report.py" job "$name" "$OUT/$name.json" "$code" "$wall" "$hits" "$misses" "$OUT/time-$name.txt"
}

# a pass over some jobs, one after the other, each with a fresh target folder: <pass> <cache or -> <jobs...>
pass() {
  local name=$1 cache=$2 job s cap
  shift 2
  s=$(now)
  for job in "$@"; do
    rm -rf target
    cap=$(capfor 1500)
    [ "$job" = codegen_linux ] && cap=$(capfor 3000)
    if [ "$cap" -lt 120 ]; then
      note "$name-$job not started: $(left) s are left"
      continue
    fi
    one "$name-$job" "$job" "$ROOT" "$cache" "$cap" 1
    note "after $name-$job: $(free_mb) MB free$([ "$cache" != - ] && echo ", the cache is $(du -sm "$cache" | cut -f1) MB")"
  done
  rm -rf target
  note "pass $name: $(span "$s" "$(now)") s for $# jobs"
}

if want P; then
  fits 900 "pass P" && pass P - $P_JOBS
fi

CACHE="$W/cache-w"
if want W; then
  if fits 1900 "pass W"; then
    [ -e "$CACHE" ] && { note "refuses: $CACHE exists"; exit 1; }
    mkdir -p "$CACHE"
    pass W "$CACHE" $JOBS
    note "cache after W: $("$AZCI" cache stats --dir "$CACHE" 2>&1 | tr '\n' ' ' | cut -c1-300)"
    cp "$CACHE/events.log" "$OUT/events-W.log" 2>/dev/null
  fi
fi
if want H; then
  if [ -d "$CACHE" ] && fits 1100 "pass H"; then
    pass H "$CACHE" $JOBS
    note "cache after H: $("$AZCI" cache stats --dir "$CACHE" 2>&1 | tr '\n' ' ' | cut -c1-300)"
    grep "	skip	" "$CACHE/events.log" 2>/dev/null | cut -f5 | sed 's/^\(.\{60\}\).*/\1/' | sort | uniq -c | sort -rn | head -n 6 | sed 's/^/PIPE H skipped by the wrapper: /'
    cp "$CACHE/events.log" "$OUT/events-H.log" 2>/dev/null
  fi
fi

# ---- G: the same jobs in a guest, with the tools of a folder store, every step tried
guest() {
  local base="$W/guest" store index tools t
  local targs=()
  mkdir -p "$base/folder"
  if [ -n "${TOOLS_URL:-}" ]; then
    # the tools of the store that is served (the Worker): one request for the index here, the files by `azci setup` and the job
    store="${TOOLS_URL%/}/v1"
    index="$base/index.json"
    curl -sS -m 60 -o "$index" "$TOOLS_URL/v1/index.json" > "$OUT/store-download.txt" 2>&1
    if [ ! -s "$index" ]; then
      note "guest: the index of $TOOLS_URL is not there: $(head -n 3 "$OUT/store-download.txt" | tr '\n' ' ' | cut -c1-200)"
      return
    fi
    note "guest: tool store $TOOLS_URL, index $(wc -c < "$index" | tr -d ' ') bytes, sha384 $(sha384sum "$index" | cut -c1-24)"
  else
    gh run download "$STORE_RUN" --repo fschutt/azul -n remote-Linux -D "$base/folder" > "$OUT/store-download.txt" 2>&1
    store="$base/folder/azci-store"
    index="$store/index.json"
    if [ ! -f "$index" ]; then
      note "guest: the folder store of run $STORE_RUN is not there: $(head -n 3 "$OUT/store-download.txt" | tr '\n' ' ' | cut -c1-200)"
      return
    fi
  fi
  tools=$(python3 -I - "$index" <<'PY'
import json, sys
index = json.load(open(sys.argv[1]))
have = sorted({row.get("name") for row in index.get("tools", []) if row.get("name")})
print("HAVE " + " ".join(have))
print("ASK " + " ".join(n for n in ["rustc", "cargo", "tar", "awk", "grep", "sed", "find", "diff", "python"] if n in have))
PY
)
  note "guest: store ${TOOLS_URL:-of run $STORE_RUN}; $(echo "$tools" | grep '^HAVE ' | cut -c1-300)"
  for t in $(echo "$tools" | grep '^ASK ' | cut -d' ' -f2-); do targs+=(--tool "$t"); done
  note "guest: tools asked for: ${targs[*]:-none}"
  (
    export AZCI_HOME="$base/home" AZ_KEYRING=file AZ_KEYRING_FILE="$base/keyring.json" AZ_BACKEND=headless AZCI_TOOLS="$store" HOME="$base/user"
    unset WASMER_CACHE_DIR WASMER_DIR AZCI_WASMER AZCI_MASTER_URL
    mkdir -p "$HOME"
    "$AZCI" setup > "$OUT/guest-setup.txt" 2>&1
    note "guest: setup exit $?: $(tr '\n' ' ' < "$OUT/guest-setup.txt" | cut -c1-240)"
    WASMER="$AZCI_HOME/wasmer/7.6.0/bin/wasmer"
    note "guest: engine $("$WASMER" --version 2>&1 | head -n 1), $(wc -c < "$WASMER") bytes, patch set $(tr -d '\n' < "$AZCI_HOME/wasmer/7.6.0/patch-set" 2>/dev/null | cut -c1-40), $(grep -c . "$AZCI_HOME/wasmer/7.6.0/patches" 2>/dev/null) patch lines"
    note "guest: features $("$WASMER" -vV 2>&1 | head -n 8 | tr '\n' ';' | cut -c1-300)"
    # whether the engine writes trace lines: the first line of RUST_LOG=wasmer_wasix=trace in the log of a job, or none
    out="$OUT/guest-trace"
    RUST_LOG=wasmer_wasix=trace "$AZCI" run --and-wait --json -- 'echo traced' > "$out.json" 2> "$out.err"
    id=$(python3 -I -c 'import json,sys; print(json.loads(open(sys.argv[1]).read().splitlines()[-1])["jobs"][0]["id"])' "$out.json" 2>/dev/null)
    [ -n "$id" ] && "$AZCI" log "$id" > "$out.log" 2>&1
    note "guest: first trace line of RUST_LOG=wasmer_wasix=trace: $(grep -h -m1 -i -e 'wasmer_wasix' -e ' TRACE ' "$out.log" "$out.err" 2>/dev/null | head -n 1 | cut -c1-220)"
    for job in $JOBS; do
      rm -rf target
      cap=$(capfor 600)
      [ "$cap" -lt 120 ] && { note "G-$job not started: $(left) s are left"; continue; }
      s=$(now)
      timed "$ROOT/$OUT/time-G-$job.txt" timeout -k 30 "$cap" "$AZCI" job "$FILE" "$job" --keep-going --unknown run --step-limit 120 "${targs[@]}" --json-to "azci-out/G-$job.json" > "$OUT/G-$job.txt" 2>&1
      code=$?
      wall=$(span "$s" "$(now)")
      cp "azci-out/G-$job.json" "$OUT/G-$job.json" 2>/dev/null
      python3 -I "$HERE/pipeline_report.py" job "G-$job" "$OUT/G-$job.json" "$code" "$wall" - - "$OUT/time-G-$job.txt"
      grep -m1 '^JOB ' "$OUT/G-$job.txt" | cut -c1-300 | sed 's/^/PIPE guest: /'
    done
    # a recorded rep of one job: the same run with the system-call trace of the engine on (RECORD=<job>, empty: none). The tables are labelled
    # "recorded rep"; its wall time is never quoted, the clean reps above are the times. The trace goes to the log of each step's guest job.
    if [ -n "${RECORD:-}" ]; then
      rec="$ROOT/$OUT/record-$RECORD"
      mkdir -p "$rec" "$base/mark"
      touch "$base/mark/start"
      rm -rf target
      cap=$(capfor ${RECORD_CAP:-1800})
      if [ "$cap" -lt 120 ]; then
        note "recorded rep of $RECORD not started: $(left) s are left"
      else
        s=$(now)
        RUST_LOG=warn,wasmer_wasix=trace NO_COLOR=1 timeout -k 30 "$cap" "$AZCI" job "$FILE" "$RECORD" --keep-going --unknown run --step-limit 120 "${targs[@]}" --json-to "azci-out/R-$RECORD.json" > "$OUT/R-$RECORD.txt" 2>&1
        code=$?
        note "recorded rep of $RECORD: exit $code, $(span "$s" "$(now)") s (recorded rep: this wall time is NOT a result)"
        cp "azci-out/R-$RECORD.json" "$OUT/R-$RECORD.json" 2>/dev/null
        logs=$(find "$W/runs" "$AZCI_HOME" -maxdepth 3 -name log -newer "$base/mark/start" 2>/dev/null)
        note "recorded rep: $(echo "$logs" | grep -c .) job logs, $(echo "$logs" | xargs -r du -ch 2>/dev/null | tail -n 1 | cut -f1) in all; engine $("$WASMER" --version 2>&1 | head -n 1), features $("$WASMER" -vV 2>&1 | head -n 8 | tr '\n' ';' | cut -c1-200)"
        note "recorded rep: first trace line: $(echo "$logs" | xargs -r grep -a -h -m1 'wasmer_wasix' 2>/dev/null | head -n 1 | cut -c1-240)"
        echo "$logs" | xargs -r cat | grep -a 'wasmer_wasix' | python3 -I "$HERE/../../azci-tools/record/trace-aggregate.py" --out "$rec" --label "$RECORD" > "$rec/aggregate.out" 2>&1
        note "recorded rep: trace-aggregate exit $?, $(ls "$rec" | tr '\n' ' ')"
        head -n 60 "$rec/trace-summary.md" 2>/dev/null | cut -c1-200 | sed 's/^/PIPE recorded rep: /'
        python3 -I "$HERE/pipeline_report.py" table "$OUT" 2>/dev/null | sed -n '/^### '"$RECORD"'/,/^### /p' | head -n 30 | sed 's/^/PIPE step table: /'
        rm -rf target
      fi
    fi
  )
  rm -rf target
}
if want G; then
  mkdir -p azci-out
  fits 1300 "pass G" && guest
fi

# ---- A: the four jobs at once, each in its own checkout, with an empty cache and then the filled one
if want A; then
  if fits 2400 "pass A"; then
    ACACHE="$W/cache-a"
    mkdir -p "$ACACHE"
    for round in AC AW; do
      cap=$(capfor 3000)
      [ "$cap" -lt 200 ] && { note "pass $round not started: $(left) s are left"; break; }
      s=$(now)
      pids=()
      for job in $JOBS; do
        dir="$W/co-$job"
        [ -d "$dir" ] || git worktree add -q --detach "$dir" HEAD > /dev/null 2>&1
        ( one "$round-$job" "$job" "$dir" "$ACACHE" "$cap" 0 ) > "$OUT/$round-$job.lines" 2>&1 &
        pids+=($!)
        sleep 3
      done
      for pid in "${pids[@]}"; do wait "$pid"; done
      note "pass $round: the four jobs at once took $(span "$s" "$(now)") s, $(free -m | awk '/Mem:/ {print $3}') MB in use at the end, $(free_mb) MB free"
      cat "$OUT"/$round-*.lines
      for job in $JOBS; do rm -rf "$W/co-$job/target"; done
    done
    cp "$ACACHE/events.log" "$OUT/events-A.log" 2>/dev/null
    note "cache after A: $("$AZCI" cache stats --dir "$ACACHE" 2>&1 | tr '\n' ' ' | cut -c1-300)"
  fi
fi

note "table of the steps (markdown; the column of GitHub is added from the file of pipeline_github.py by hand):"
python3 -I "$HERE/pipeline_report.py" table "$OUT" | tee "$OUT/table.md"
if ls "$OUT"/G-*.json > /dev/null 2>&1; then
  note "the steps of the guest jobs, the slowest first (measured, clean reps; the native column is not in this run unless the native passes ran):"
  python3 -I "$HERE/pipeline_report.py" rank "$OUT" "$OUT" | tee "$OUT/rank.md"
fi
note "calibration of the plan against these passes (the plan column is MODEL OUTPUT, every other number is measured):"
python3 -I "$HERE/pipeline_report.py" calibrate "$OUT" "$OUT/plan.json" "$HERE/pipeline-github_2026-12-14.json" "$OUT/plan-lanes.json" | tee "$OUT/calibration.md"
note "done after $((SECONDS - START)) s"
