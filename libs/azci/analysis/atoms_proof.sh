#!/usr/bin/env bash
# The proof that a package tool gets the compiled modules of its atoms from the tool store, on a CI runner (Linux x86-64).
#   bash libs/azci/analysis/atoms_proof.sh <label> [notests]
# One ATOMSPROOF line for each measurement. The files are in target/out/atoms: the answer, the numbers, the log and the supervisor's lines of
# every case. Each number is measured on the runner that printed it; a number that is read from a document says so.
#
# The store is the folder store of run STORE_RUN (21 tools, 42 compiled modules, both engines). The same azci binary runs every case, and only
# the store differs:
#   with     the folder as it is
#   without  the same folder with the rows of the table `artifacts` taken out (the files are shared), so that every module is compiled here
# Each case starts with an empty Wasmer cache and a data folder of azci that has the tools already (the warm-up job fetched them and read their atoms).
set -u
LABEL=${1:-run}
STORE_RUN=${STORE_RUN:-49302738388}
OUT="$PWD/target/out/atoms"
W="${RUNNER_TEMP:-$PWD/target}/azci-atoms-proof"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
mkdir -p "$OUT" "$W"
note() { echo "ATOMSPROOF $*"; }
now() { date +%s; }
now_ms() { date +%s%3N; }
cap() { local seconds=$1; shift; if command -v timeout >/dev/null 2>&1; then timeout "$seconds" "$@"; else "$@"; fi; }
export CARGO_TERM_COLOR=never
PROFILE=e2e-dll
COMMON="-p azlin-azci --no-default-features --features metrics-db"
note "label $LABEL machine $(uname -sm) $(getconf _NPROCESSORS_ONLN 2>/dev/null) cpus, commit $(git rev-parse HEAD 2>/dev/null)"
note "cpu features of the baseline x86-64-v3 that this machine has: $(grep -o -w -E 'sse2|pni|ssse3|sse4_1|sse4_2|popcnt|avx|avx2|bmi1|bmi2|fma|abm' /proc/cpuinfo | sort -u | tr '\n' ' ')"
note "libgcc: $(dpkg -s libgcc-s1 2>/dev/null | grep -m1 '^Version' | tr -d '\n'), glibc $(getconf GNU_LIBC_VERSION 2>/dev/null)"

s=$(now)
cargo build --profile $PROFILE $COMMON > "$OUT/build.txt" 2>&1
code=$?
note "build exit $code seconds $(( $(now) - s )) warnings: $(grep '^warning: ' "$OUT/build.txt" | grep -vc 'generated' || true), errors: $(grep -c '^error' "$OUT/build.txt" || true)"
[ "$code" = 0 ] || { grep -a -m20 -e '^error' -A6 "$OUT/build.txt" | cut -c1-200; exit 1; }
AZCI="$PWD/target/$PROFILE/azci"

if [ "${2:-}" != notests ]; then
  s=$(now)
  cargo test --profile $PROFILE $COMMON --no-fail-fast > "$OUT/test.txt" 2>&1
  code=$?
  passed=$(grep -h '^test result:' "$OUT/test.txt" | awk '{p += $4; f += $6} END {print p+0 " passed, " f+0 " failed"}')
  note "tests exit $code seconds $(( $(now) - s )): $passed; warnings: $(grep '^warning: ' "$OUT/test.txt" | grep -vc 'generated' || true), errors: $(grep -c '^error' "$OUT/test.txt" || true)"
  note "tests of the atoms and the compiled modules: $(grep -c -e '^test atoms::tests::.* ok$' -e '^test compiled::tests::.* ok$' "$OUT/test.txt") ok, $(grep -c -e '^test atoms::tests::.* FAILED$' -e '^test compiled::tests::.* FAILED$' "$OUT/test.txt") failed"
  grep -a -e '^test .* FAILED$' "$OUT/test.txt" | head -n 20 | while IFS= read -r line; do note "failed: $line"; done
fi

# the folder store of the run STORE_RUN, and the same folder without its compiled modules
mkdir -p "$W/folder"
gh run download "$STORE_RUN" --repo fschutt/azul -n remote-Linux -D "$W/folder" > "$OUT/store-download.txt" 2>&1
STORE="$W/folder/azci-store"
[ -f "$STORE/index.json" ] || { note "the folder store of run $STORE_RUN is not there: $(head -n 3 "$OUT/store-download.txt" | tr '\n' ' ' | cut -c1-200)"; exit 1; }
note "store of run $STORE_RUN: $(ls "$STORE/blobs" | wc -l) blobs, $(du -sb "$STORE" | cut -f1) bytes"
python3 -I - "$STORE" "$W/store-without" <<'PY'
import json, os, sys

store, without = sys.argv[1], sys.argv[2]
index = json.load(open(os.path.join(store, "index.json")))
tables = index.get("tables", {})
rows = tables.get("artifacts", {}).get("rows", [])
by = {}
for row in rows:
    key = (row.get("target"), row.get("cpu"), row.get("compiler"), row.get("patch_set", "")[:19])
    by[key] = by.get(key, 0) + 1
print(f"ATOMSPROOF store: {len(index.get('tools', []))} tool rows, {len(rows)} artifact rows (read from the folder)")
for key, count in sorted(by.items()):
    print(f"ATOMSPROOF store rows: {count} for {key[0]} {key[1]} {key[2]} patch set {key[3]}...")
tables.setdefault("artifacts", {"schema": None, "rows": []})["rows"] = []
os.makedirs(without, exist_ok=True)
json.dump(index, open(os.path.join(without, "index.json"), "w"))
link = os.path.join(without, "blobs")
if not os.path.exists(link):
    os.symlink(os.path.join(store, "blobs"), link)
PY
[ "$?" = 0 ] || exit 1
WITH="$STORE"
WITHOUT="$W/store-without"

# the checkout of the jobs, and the Wasmer of the store (the engine of the folder, with the digests of its patches)
CHECKOUT="$W/checkout"
mkdir -p "$CHECKOUT"
( cd "$CHECKOUT" && git init -q . 2>/dev/null; echo tracked > input.txt; git add input.txt )
export AZCI_HOME="$W/azci-home" AZ_KEYRING=file AZ_KEYRING_FILE="$W/keyring.json" AZ_BACKEND=headless
export HOME="$W/user"
mkdir -p "$HOME"
unset WASMER_CACHE_DIR WASMER_DIR AZCI_WASMER AZCI_MASTER_URL
( cd "$CHECKOUT" && AZCI_TOOLS="$WITH" "$AZCI" setup > "$OUT/setup.txt" 2>&1 )
note "setup exit $?: $(tr '\n' ' ' < "$OUT/setup.txt" | cut -c1-300)"
WASMER="$AZCI_HOME/wasmer/7.6.0/bin/wasmer"
note "wasmer: $("$WASMER" --version 2>&1 | head -n 1), $(wc -c < "$WASMER") bytes, sha256 $(sha256sum "$WASMER" | cut -d' ' -f1)"
note "patch set of this engine (a digest of its patches, from the folder store): $(cat "$AZCI_HOME/wasmer/7.6.0/patch-set" 2>/dev/null | tr -d '\n' | cut -c1-80)"
note "patches of this engine: $(grep -c . "$AZCI_HOME/wasmer/7.6.0/patches" 2>/dev/null) lines"

# One case: <name> <store> <tools, in words> <wasmer cache folder> <command>. The job runs from `azci run --and-wait --json`.
JOBS_BASE='echo ok; ls / | head -n 1; echo done'
case_run() {
  local name=$1 store=$2 tools=$3 cache=$4 command=$5 tool t0 t1 id
  local args=()
  for tool in $tools; do args+=(--tool "$tool"); done
  mkdir -p "$cache"
  t0=$(now_ms)
  ( cd "$CHECKOUT" && cap 1200 env "AZCI_TOOLS=$store" "WASMER_CACHE_DIR=$cache" "$AZCI" run --and-wait --json "${args[@]}" -- "$command" > "$OUT/$name.json" 2> "$OUT/$name.err" )
  t1=$(now_ms)
  id=$(python3 -I -c 'import json,sys; print(json.loads(open(sys.argv[1]).read().splitlines()[-1])["jobs"][0]["id"])' "$OUT/$name.json" 2>/dev/null)
  if [ -n "$id" ]; then
    ( cd "$CHECKOUT" && env "AZCI_TOOLS=$store" "$AZCI" metrics "$id" > "$OUT/$name.metrics" 2>&1 )
    ( cd "$CHECKOUT" && env "AZCI_TOOLS=$store" "$AZCI" log "$id" > "$OUT/$name.log" 2>&1 )
  fi
  python3 -I "$HERE/atoms_case.py" "$name" "$OUT" "$cache" "$store/index.json" "$((t1 - t0))"
}

TIME="TIMEFORMAT='guest-seconds %R'; time"
# the warm-up: the tools come into the data folder, their atoms are read, the packages are copied. Nothing of it is in the cases. The Wasmer
# cache of the warm-up is thrown away, and the store has no compiled modules, so nothing is placed.
case_run warmup "$WITHOUT" "rustc python find" "$W/cache-warmup" "true"

for tool in base rustc python find; do
  case $tool in
    base) tools=""; command="$TIME { $JOBS_BASE; }";;
    rustc) tools="rustc"; command="$TIME rustc --version";;
    python) tools="python"; command="$TIME python --version";;
    find) tools="find"; command="$TIME find /work -maxdepth 1 -name input.txt | xargs echo found:";;
  esac
  # a time of a pipeline would measure the pipeline: the pipeline of find is one command line, so the time is that of the whole line
  case_run "without-$tool-cold" "$WITHOUT" "$tools" "$W/cache-without-$tool" "$command"
  case_run "with-$tool-cold" "$WITH" "$tools" "$W/cache-with-$tool" "$command"
  if [ "$tool" = rustc ] || [ "$tool" = python ]; then
    case_run "without-$tool-warm" "$WITHOUT" "$tools" "$W/cache-without-$tool" "$command"
    case_run "with-$tool-warm" "$WITH" "$tools" "$W/cache-with-$tool" "$command"
  fi
done

# the same output with and without
outsum() { grep -v -e guest-seconds -e '^tools:' "$1" 2>/dev/null | sha256sum | cut -c1-12; }
for tool in base rustc python find; do
  note "output of $tool: without $(outsum "$OUT/without-$tool-cold.log"), with $(outsum "$OUT/with-$tool-cold.log") (sha256 of the log without the time line and the lines of the supervisor)"
done
note "disk: store $(du -sm "$STORE" | cut -f1) MB, data folder of azci $(du -sm "$AZCI_HOME" | cut -f1) MB, caches $(du -sm "$W"/cache-* | awk '{s += $1} END {print s}') MB"
note "done"
