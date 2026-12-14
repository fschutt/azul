#!/usr/bin/env bash
# The proof that a job runs from the bash and the coreutils of the tool store, offline, on a CI runner (Linux, with sudo). The same
# script runs on the commit before the change and on the commit with it; each number it prints is measured on the runner that printed it.
#   bash libs/azci/analysis/pin_proof.sh <label>
# One PINPROOF line for each step. The output is in target/out/pin: the log of each case, the files of the Wasmer cache after it.
#
# The store is a folder with the two packages that tools.json pins (bash 1.0.25, coreutils 1.0.27), downloaded once from their
# addresses and checked against their SHA-256. Each case starts with an empty Wasmer cache.
set -u
LABEL=${1:-run}
OUT="$PWD/target/out/pin"
W="${RUNNER_TEMP:-$PWD/target}/azci-pin-proof"
mkdir -p "$OUT" "$W"
note() { echo "PINPROOF $*"; }
now() { date +%s; }
cap() { local seconds=$1; shift; if command -v timeout >/dev/null 2>&1; then timeout "$seconds" "$@"; else "$@"; fi; }
export CARGO_TERM_COLOR=never
PROFILE=e2e-dll
COMMON="-p azlin-azci --no-default-features --features metrics-db"
note "label $LABEL machine $(uname -sm) $(getconf _NPROCESSORS_ONLN 2>/dev/null) cpus, commit $(git rev-parse HEAD 2>/dev/null)"

s=$(now)
cargo build --profile $PROFILE $COMMON > "$OUT/build.txt" 2>&1
code=$?
note "build exit $code seconds $(( $(now) - s )) warnings in libs/azci/src: $(grep -c -e '--> libs/azci/src/' "$OUT/build.txt")"
[ "$code" = 0 ] || { tail -n 30 "$OUT/build.txt"; exit 1; }
AZCI="$PWD/target/$PROFILE/azci"

# the unit tests: the count says whether the change is in this commit (the tests of the base are named base); `notests` leaves them out
if [ "${2:-}" != notests ]; then
  s=$(now)
  cargo test --profile $PROFILE $COMMON --no-fail-fast > "$OUT/test.txt" 2>&1
  code=$?
  passed=$(grep -h '^test result:' "$OUT/test.txt" | awk '{p += $4; f += $6} END {print p+0 " passed, " f+0 " failed"}')
  note "tests exit $code seconds $(( $(now) - s )): $passed; warnings in libs/azci/src: $(grep -c -e '--> libs/azci/src/' "$OUT/test.txt")"
  note "tests of the base: $(grep -c -e '^test runner::tests::.*base.* ok$' -e '^test tool_use::tests::.*base.* ok$' "$OUT/test.txt") ok, $(grep -c -e '^test runner::tests::.* FAILED$' -e '^test tool_use::tests::.* FAILED$' "$OUT/test.txt") failed"
fi

# the pinned packages of tools.json, from their addresses, and the store that holds them
python3 - "$W" <<'PY'
import hashlib, json, os, subprocess, sys

w = sys.argv[1]
tools = {t["name"]: t for t in json.load(open("libs/azci-tools/tools.json"))["tools"]}
os.makedirs(os.path.join(w, "store", "blobs"), exist_ok=True)
rows = []
for name in ["bash", "coreutils"]:
    t = tools[name]
    path = os.path.join(w, name + ".webc")
    if not os.path.exists(path):
        subprocess.run(["curl", "-sSfL", "--max-time", "300", "-o", path, t["url"]], check=True)
    data = open(path, "rb").read()
    if hashlib.sha256(data).hexdigest() != t["sha256"]:
        sys.exit(f"{name}: the file is not the pinned one")
    digest = hashlib.sha384(data).hexdigest()
    open(os.path.join(w, "store", "blobs", "sha384-" + digest), "wb").write(data)
    rows.append({
        "name": name, "version": t["version"], "target": "wasm32-wasix", "digest": "sha384:" + digest,
        "size": len(data), "chunks": -(-len(data) // 524288), "file": name + ".webc", "source": "pin-proof",
        "smoke": "ok", "provenance": None, "env": "[]",
    })
    print(f"PINPROOF pinned {name} {t['version']}: {len(data)} bytes, sha256 {t['sha256']}")
json.dump({"format": 1, "tools": rows, "tables": {}}, open(os.path.join(w, "store", "index.json"), "w"))
os.makedirs(os.path.join(w, "nomaster"), exist_ok=True)
json.dump({"format": 1, "tools": [], "tables": {}}, open(os.path.join(w, "nomaster", "index.json"), "w"))
os.makedirs(os.path.join(w, "emptystore"), exist_ok=True)
json.dump({"format": 1, "tools": [], "tables": {}}, open(os.path.join(w, "emptystore", "index.json"), "w"))
PY
[ "$?" = 0 ] || exit 1

# the checkout of the jobs, and the Wasmer that AzCI gets by itself (the master is an empty folder: the official release)
CHECKOUT="$W/checkout"
mkdir -p "$CHECKOUT"
( cd "$CHECKOUT" && git init -q . 2>/dev/null; echo tracked > input.txt; git add input.txt )
export AZCI_HOME="$W/azci-home" AZCI_MASTER_URL="$W/nomaster" AZ_KEYRING=file AZ_KEYRING_FILE="$W/keyring.json" AZ_BACKEND=headless
export HOME="$W/user"
mkdir -p "$HOME"
( cd "$CHECKOUT" && "$AZCI" setup > "$OUT/setup.txt" 2>&1 )
WASMER="$AZCI_HOME/wasmer/7.6.0/bin/wasmer"
note "wasmer $("$WASMER" --version 2>&1 | head -n 1) at $WASMER"
"$WASMER" run --help > "$OUT/wasmer-run-help.txt" 2>&1
note "wasmer run has --include-webc: $(grep -c -e '--include-webc' "$OUT/wasmer-run-help.txt") line(s), --offline: $(grep -c -e '--offline' "$OUT/wasmer-run-help.txt") line(s)"

# a command in a network of its own with nothing in it, as the same user and with the variables of this script
offline() {
  sudo unshare -n -- sudo -u "$(id -un)" env "PATH=$PATH" "HOME=$HOME" "AZCI_HOME=$AZCI_HOME" "AZCI_MASTER_URL=$AZCI_MASTER_URL" \
    AZ_KEYRING=file "AZ_KEYRING_FILE=$AZ_KEYRING_FILE" AZ_BACKEND=headless "$@"
}
offline curl -sS --max-time 8 -o /dev/null https://registry.wasmer.io/graphql > "$OUT/offline-probe.txt" 2>&1
probe=$?
note "a request to the registry in the network of its own: exit $probe (0 would mean the network is not blocked), $(head -n 1 "$OUT/offline-probe.txt" | cut -c1-120)"

# one case: <name> <store> <network: open|blocked>
JOB='printf "bash %s\n" "$BASH_VERSION"; printf "b\na\nc\n" | sort | tr "\n" " "; echo; ls / | head -n 3 | wc -l; echo done'
case_run() {
  local name=$1 store=$2 net=$3 engine=${4:-} s code cache="$W/cache-$1" log="$OUT/case-$1"
  local envs=("AZCI_TOOLS=$store" "WASMER_CACHE_DIR=$cache")
  [ -n "$engine" ] && envs+=("AZCI_WASMER=$engine")
  mkdir -p "$cache"
  s=$(now)
  if [ "$net" = blocked ]; then
    ( cd "$CHECKOUT" && offline "${envs[@]}" timeout 900 "$AZCI" run --and-wait -- "$JOB" > "$log.out" 2> "$log.err" )
  else
    ( cd "$CHECKOUT" && cap 900 env "${envs[@]}" "$AZCI" run --and-wait -- "$JOB" > "$log.out" 2> "$log.err" )
  fi
  code=$?
  find "$cache" -type f | sed "s|^$cache/||" | sort > "$log.cache"
  note "case $name (store $(basename "$store"), network $net) exit $code seconds $(( $(now) - s )): job output lines $(wc -l < "$log.out"), ok $(grep -c '^done$' "$log.out"), sorted $(grep -c '^a b c ' "$log.out")"
  note "case $name cache: $(wc -l < "$log.cache") files, checkouts $(grep -c '^checkouts/' "$log.cache"), queries $(grep -c 'queries' "$log.cache"), compiled $(grep -c '^compiled/' "$log.cache")"
  for line in $(grep '^compiled/' "$log.cache"); do note "case $name compiled $line"; done
  grep -e '^tools:' "$log.err" | cut -c1-260 | while IFS= read -r line; do note "case $name says $line"; done
  tail -n 5 "$log.err" | cut -c1-220 | while IFS= read -r line; do note "case $name stderr $line"; done
  tail -n 5 "$log.out" | cut -c1-160 | while IFS= read -r line; do note "case $name out $line"; done
}

# the atoms of the pinned packages: the names under which Wasmer keeps their compiled modules
note "pinned atoms: bash 5B37A9F95FCA50F55024B7FC37B786FA80024E55320266CB19936729D24C70CE, coreutils 6CF91FA11CE37023DA12143AAB660829F94B825D005A9C0E62971C15CCD51387 (read from the packages, measured on a Mac)"
if command -v strace >/dev/null 2>&1; then note "strace is here"; else note "strace is not here"; fi

case_run open "$W/store" open
case_run blocked "$W/store" blocked
case_run nobase "$W/emptystore" open
# no store of the user's own: the master is an empty folder, so the base is not there and the job asks the registry, saying so
( cd "$CHECKOUT" && unset AZCI_TOOLS; mkdir -p "$W/cache-master"; WASMER_CACHE_DIR="$W/cache-master" cap 900 "$AZCI" run --and-wait -- 'echo master-case-ok' > "$OUT/case-master.out" 2> "$OUT/case-master.err"; echo "exit $?" >> "$OUT/case-master.out" )
note "case master (no store of its own, the master has nothing): $(tr '\n' ' ' < "$OUT/case-master.out" | cut -c1-120)"
grep -e '^tools:' "$OUT/case-master.err" | cut -c1-300 | while IFS= read -r line; do note "case master says $line"; done
# the Wasmer of the tool store (the build of run 49031139167, with the patches of that day), not the official release
ENGINE_RUN=49031139167
if [ "$(uname -m)" = x86_64 ] && command -v gh >/dev/null 2>&1; then
  mkdir -p "$W/engine"
  gh run download "$ENGINE_RUN" --repo fschutt/azul -n remote-Linux -D "$W/engine" > "$OUT/engine-download.txt" 2>&1
  ENGINE=$(find "$W/engine" -type f -name 'wasmer-7.6.0-x86_64-unknown-linux-gnu' | head -n 1)
  if [ -n "$ENGINE" ]; then
    chmod +x "$ENGINE"
    note "store engine: $(wc -c < "$ENGINE") bytes, sha256 $(sha256sum "$ENGINE" | cut -d' ' -f1), $("$ENGINE" --version 2>&1 | head -n 1)"
    "$ENGINE" run --help > "$OUT/engine-run-help.txt" 2>&1
    note "store engine run --help: --include-webc $(grep -c -e '--include-webc' "$OUT/engine-run-help.txt") line(s), --offline $(grep -c -e '--offline' "$OUT/engine-run-help.txt") line(s)"
    case_run engine-open "$W/store" open "$ENGINE"
    case_run engine-blocked "$W/store" blocked "$ENGINE"
  else
    note "store engine: not found in the artifact of run $ENGINE_RUN: $(head -n 2 "$OUT/engine-download.txt" | tr '\n' ' ' | cut -c1-200)"
  fi
else
  note "store engine: not tried (gh here: $(command -v gh >/dev/null 2>&1 && echo yes || echo no), machine $(uname -m))"
fi
note "done"
