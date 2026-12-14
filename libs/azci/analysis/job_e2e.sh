#!/usr/bin/env bash
# The e2e jobs of rust.yml through `AzCI job`, on one CI runner, in two parts.
#   N  native, in this checkout: the jobs that make the files first (test_lib_e2e_build, codegen_linux), then the jobs that need
#      them with the files given by --assume. The jobs they wait for are assumed.
#   G  in a guest: the same jobs and the other e2e jobs, every step tried (--keep-going), so that each blocker shows, with the
#      files of part N given for the jobs that need them.
#      The files of part N are given when they are there (part G in a run of its own has none: the download step is then a
#      blocker of its own, and says so).
#   T  the jobs that stopped on a program the guest lacks, again, with tools of the master store (not up: every job stops at once)
#   O  the same jobs with a store built in this run: coreutils, tar and awk made by the scripts of the tools branch, in a database file
#      that AZCI_TOOLS names, the tools kept packed (azc1). The master is not asked.
#   bash libs/azci/analysis/job_e2e.sh <AzCI> [native|guest|tools|own|all]
# One line starting with JOB for each job, and the report of each job after it. CI runners only.
set -u
AZCI=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
PART=${2:-all}
FILE=.github/workflows/rust.yml
W="${RUNNER_TEMP:-$HOME}/azci-job-e2e"
OUT=target/out/job-e2e
ART=target/azci-art
mkdir -p "$W/nomaster" "$OUT" "$ART"
echo '{"format":1,"tools":[],"tables":{}}' > "$W/nomaster/index.json"
export AZCI_HOME="$W/home" AZLIN_CI_RUNS="$W/runs" AZCI_MASTER_URL="$W/nomaster"
echo "J machine: $(nproc) cpus $(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2 | sed 's/^ //') $(free -m | awk '/Mem:/ {print $2}') MB, $(df -m . | awk 'NR==2 {print $4}') MB free"

# one <name> <job> <options...>
one() {
  local name=$1 job=$2
  shift 2
  local start code
  start=$(date +%s.%N)
  "$AZCI" job "$FILE" "$job" --json-to "$OUT/$name.json" "$@" > "$OUT/$name.txt" 2>&1
  code=$?
  echo "J $name exit=$code wall=$(awk -v a="$start" -v b="$(date +%s.%N)" 'BEGIN { printf "%.1f", b - a }')"
  grep '^JOB ' "$OUT/$name.txt" | cut -c1-400
  grep -v '^JOB ' "$OUT/$name.txt" | cut -c1-260 | head -n 70 | sed "s/^/J $name: /"
  df -m . | awk -v n="$name" 'NR==2 {print "J " n " disk free " $4 " MB"}'
}

if [ "$PART" = native ] || [ "$PART" = all ]; then
  echo "J part N: native"
  one n1-test_lib_e2e_build test_lib_e2e_build --native --unknown run --collect "$ART/a"
  one n2-test_lib_e2e-shard1 test_lib_e2e --cell 1 --native --unknown run --assume "test_lib_e2e_build=$ART/a"
  one n3-codegen_linux codegen_linux --native --unknown run --collect "$ART/b"
  one n4-e2e_headless e2e_headless --native --unknown run --assume "codegen_linux=$ART/b"
  git checkout -q -- . 2> /dev/null
fi

# given <name> <dir>: the option that gives the files of a job, when the folder is there
given() {
  if [ -d "$2" ]; then echo "--assume $1=$2"; else echo "--keep-going"; fi
}

if [ "$PART" = guest ] || [ "$PART" = all ]; then
  echo "J part G: guest, every step tried"
  one g1-test_lib_e2e_build test_lib_e2e_build --keep-going --unknown run --step-limit 120
  one g2-test_lib_e2e-shard1 test_lib_e2e --cell 1 --keep-going --unknown run --step-limit 120 $(given test_lib_e2e_build "$ART/a")
  one g3-codegen_linux codegen_linux --keep-going --unknown run --step-limit 120
  one g4-e2e_headless e2e_headless --keep-going --unknown run --step-limit 120 $(given codegen_linux "$ART/b")
  one g5-test_lib_e2e_total test_lib_e2e_total --keep-going --unknown run --step-limit 120
  one g6-export_code_e2e export_code_e2e --keep-going --unknown run --step-limit 120
  one g7-build_dll_e2e build_dll_e2e --keep-going --unknown run --step-limit 120
  one g8-e2e_native e2e_native --keep-going --unknown run --step-limit 120
  one g9-e2e_native_expensive e2e_native_expensive --keep-going --unknown run --step-limit 120
fi

# T: the jobs that stopped on a program the guest lacks, again, with the tools of the master store (what the store gives is the question:
#    the master of the other parts is an empty folder, on purpose)
if [ "$PART" = tools ]; then
  echo "J part T: guest, with tools of the master store"
  unset AZCI_MASTER_URL
  curl -sS -m 30 -o /dev/null -w 'J master index: http %{http_code} in %{time_total} s\n' https://tools.azlin.io/v1/index.json 2>&1 | head -n 2
  T="--tool coreutils --tool tar --tool awk --tool grep --tool sed --tool find"
  one t2-test_lib_e2e-shard1 test_lib_e2e --cell 1 --keep-going --unknown run --step-limit 120 $T $(given test_lib_e2e_build "$ART/a")
  one t4-e2e_headless e2e_headless --keep-going --unknown run --step-limit 120 $T $(given codegen_linux "$ART/b")
  one t6-export_code_e2e export_code_e2e --keep-going --unknown run --step-limit 120 $T
  one t7-build_dll_e2e build_dll_e2e --keep-going --unknown run --step-limit 120 $T
  one t8-e2e_native e2e_native --keep-going --unknown run --step-limit 120 $T
fi

# O: a store of our own, built here. The scripts are the tools agent's (branch ci-wip/azci-tools): they are taken into this runner's
#    checkout and never written back.
if [ "$PART" = own ]; then
  echo "J part O: guest, with a store built in this run"
  # the upload of the checkout must know the encodings (AZCI_POLICY); if it does not, the scripts of the tools branch are taken
  if [ ! -f libs/azci-tools/ingest.sh ] || ! grep -q AZCI_POLICY libs/azci-tools/upload.py; then
    git fetch -q --depth=1 origin ci-wip/azci-tools 2>&1 | head -n 3
    git checkout -q FETCH_HEAD -- libs/azci-tools 2>&1 | head -n 3
  fi
  echo "J scripts of the tools branch: $(ls libs/azci-tools 2>/dev/null | tr '\n' ' ')"
  INGEST="$PWD/target/ingest"
  mkdir -p "$INGEST"
  start=$(date +%s)
  AZCI_OUT="$INGEST" bash libs/azci-tools/ingest.sh bash coreutils tar awk 2>&1 | tail -n 40 | cut -c1-200 | sed 's/^/J ingest: /'
  echo "J ingest took $(( $(date +%s) - start )) s"
  ls -l "$INGEST/files" 2>/dev/null | awk 'NR > 1 {print "J ingested: " $5 " " $9}'
  STORE="$PWD/target/own-store.db"
  # the tools are kept packed (azc1), as the master would: the guest jobs read them through the decoder
  printf '{"default":"azc1","kinds":{}}\n' > "$W/policy-azc1.json"
  AZCI_POLICY="$W/policy-azc1.json" AZCI_PACK="$AZCI" AZCI_SQLITE="$STORE" python3 -I libs/azci-tools/upload.py "$INGEST" 2>&1 | tail -n 20 | cut -c1-200 | sed 's/^/J upload: /'
  # the store must keep the tools packed, else the guests do not read through the decoder
  python3 -I - "$STORE" <<'EOF' || { echo "J upload: the store does not keep its tools as azc1"; exit 1; }
import sqlite3, sys
db = sqlite3.connect(sys.argv[1])
rows = db.execute("SELECT name, encoding, size, stored_size FROM tools ORDER BY name").fetchall()
for name, encoding, size, stored in rows:
    print(f"J store: {name} {encoding} {size} bytes plain, {stored} bytes stored")
sys.exit(0 if rows and all(r[1] == "azc1" for r in rows) else 1)
EOF
  if [ -x "$INGEST/wasmer/bin/wasmer" ]; then export AZCI_WASMER="$INGEST/wasmer/bin/wasmer"; fi
  export AZCI_TOOLS="$STORE"
  "$AZCI" tool ls 2>&1 | head -n 20 | cut -c1-200 | sed 's/^/J tool ls: /'
  T="--tool coreutils --tool tar --tool awk"
  one o2-test_lib_e2e-shard1 test_lib_e2e --cell 1 --keep-going --unknown run --step-limit 120 $T $(given test_lib_e2e_build "$ART/a")
  one o4-e2e_headless e2e_headless --keep-going --unknown run --step-limit 120 $T $(given codegen_linux "$ART/b")
  one o6-export_code_e2e export_code_e2e --keep-going --unknown run --step-limit 120 $T
  one o7-build_dll_e2e build_dll_e2e --keep-going --unknown run --step-limit 120 $T
  one o8-e2e_native e2e_native --keep-going --unknown run --step-limit 120 $T
  one o1-test_lib_e2e_build test_lib_e2e_build --keep-going --unknown run --step-limit 120 $T
  one o3-codegen_linux codegen_linux --keep-going --unknown run --step-limit 120 $T
  one o5-test_lib_e2e_total test_lib_e2e_total --keep-going --unknown run --step-limit 120 $T
fi

# S: the steps of the jobs that ran natively, read from their scripts alone, with the seconds each took
if [ "$PART" = native ] || [ "$PART" = all ]; then
  echo "J part S: the steps read from their scripts (trace static), the seconds of part N"
  EX=azci-export
  for pair in n1-test_lib_e2e_build:test_lib_e2e_build n3-codegen_linux:codegen_linux n4-e2e_headless:e2e_headless; do
    name=${pair%%:*}
    job=${pair##*:}
    "$AZCI" export "$FILE" --dir "$EX" --job "$job" --unknown run > /dev/null 2>&1
    : > "$W/static-$job.txt"
    for f in $(ls "$EX" | grep -E "^${job}\.[0-9]+\.sh$" | sort -t. -k2 -n); do
      echo "bash $EX/$f" >> "$W/static-$job.txt"
    done
    "$AZCI" trace static "$W/static-$job.txt" --times "$OUT/$name.json" 2>&1 | cut -c1-220 | sed "s/^/S $job: /"
  done
fi
