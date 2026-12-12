#!/usr/bin/env bash
# measure.sh <set>: runs cargo commands of rust.yml natively, each in a fresh target folder, with the compiler wrapper of AzCI
# writing one line per rustc call (crate, profile, peak memory, wall time; see libs/azci/src/rustc_measure.rs), a sample of the
# machine's memory every two seconds, and builds the table (measure_table.py) at the end.
#
#   scripts/remote.sh run <sha> ubuntu-22.04 'bash libs/azci/analysis/measure.sh a' --codegen --artifacts 'target/measure/*'
#
#   a      azul-doc release, azul-dll e2e-dll (as Build E2E DLL), azul-dll dev with build-dll, the library tests of the
#          engine crates (compiled, not run), azul-dll for wasm32
#   b      azul-dll prod-release dist, the shared library (as Build lean libazul)
#   all    both
#
# The files are in target/measure: records.jsonl.gz, mem.txt.gz, phases.txt, machine.json, table/table.json, table/table.md and
# the end of each command's log. The target folders are in $RUNNER_TEMP, cleaned after each command with `cargo clean`.
set -u
set_name="${1:-a}"
OUT=target/measure
WORK="${RUNNER_TEMP:-$HOME}/azci-measure"
mkdir -p "$OUT" "$WORK"
: > "$OUT/records.jsonl"
: > "$OUT/phases.txt"
: > "$OUT/mem.txt"

if [ ! -x /usr/bin/time ]; then
  sudo apt-get update -qq || true
  sudo apt-get install -y time
fi
/usr/bin/time -f %M true 2>&1 | head -1

echo "=== the wrapper"
cargo build --profile e2e-dll -p azlin-azci --no-default-features 2>&1 | tail -3
AZCI="$PWD/target/e2e-dll/azci"
[ -x "$AZCI" ] || { echo "no $AZCI"; exit 1; }

MACHINE_CPU="$(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2- | sed 's/^ *//')" \
MACHINE_CORES="$(nproc)" \
MACHINE_RAM_KB="$(awk '/^MemTotal/ {print $2}' /proc/meminfo)" \
MACHINE_KERNEL="$(uname -sr)" \
MACHINE_OS="$(. /etc/os-release && echo "$PRETTY_NAME")" \
MACHINE_RUSTC="$(rustc -vV | grep '^release')" \
MACHINE_IMAGE="${ImageVersion:-}" \
python3 -I - > "$OUT/machine.json" <<'PY'
import json, os
e = os.environ
print(json.dumps({
    "cpu_model": e["MACHINE_CPU"], "cores_logical": int(e["MACHINE_CORES"]), "ram_mb": int(e["MACHINE_RAM_KB"]) // 1024,
    "kernel": e["MACHINE_KERNEL"], "os": e["MACHINE_OS"], "rustc": e["MACHINE_RUSTC"], "runner_image": e["MACHINE_IMAGE"],
}))
PY
cat "$OUT/machine.json"; echo

sampler() {
  while :; do
    read -r total avail < <(awk '/^MemTotal/ {t=$2} /^MemAvailable/ {a=$2} END {print t, a}' /proc/meminfo)
    top="$(ps -eo rss=,comm= --sort=-rss | head -3 | awk '{printf "%s:%s ", $1, $2}')"
    echo "$(date +%s) $total $avail $top"
    sleep 2
  done >> "$OUT/mem.txt"
}
sampler &
SAMPLER=$!

# measure <label> <command...>
measure() {
  local label="$1"; shift
  local dir="$WORK/$label" start code
  echo "=== measure: $label: $*"
  df -h "$WORK" | tail -1
  start=$(date +%s)
  RUSTC_WRAPPER="$AZCI" AZCI_RUSTC_MEASURE="$PWD/$OUT/records.jsonl" AZCI_MEASURE_LABEL="$label" \
    CARGO_TARGET_DIR="$dir" "$@" > "$OUT/$label.log" 2>&1
  code=$?
  echo "$label $start $(date +%s) $code" >> "$OUT/phases.txt"
  echo "--- $label: exit $code in $(( $(date +%s) - start )) s, $(wc -l < "$OUT/records.jsonl") records so far"
  tail -n 3 "$OUT/$label.log"
  du -sh "$dir" 2>/dev/null | tail -1
  df -h "$WORK" | tail -1
  CARGO_TARGET_DIR="$dir" cargo clean 2>&1 | tail -1
}

case "$set_name" in
  a|all)
    measure azul-doc-release cargo build -r -p azul-doc
    measure dll-e2e cargo build --profile e2e-dll -p azul-dll --features build-dll,debug-server,alloc-stats
    measure dll-dev cargo build -p azul-dll --features build-dll
    measure engine-tests cargo test -p azul-css -p azul-core -p azul-layout -p webrender -p webrender_build --lib --tests \
      --features azul-core/serde-json,azul-core/url,azul-layout/json,azul-layout/e2e-server,azul-layout/updater --no-run
    rustup target add wasm32-unknown-unknown 2>&1 | tail -1
    measure dll-wasm32-check cargo check --target wasm32-unknown-unknown -p azul-dll --no-default-features --features link-static,logging
    ;;
esac
case "$set_name" in
  b|all)
    measure dll-prod-shared cargo rustc --profile prod-release -p azul-dll --features=dist --lib --crate-type cdylib --crate-type rlib
    ;;
esac

kill "$SAMPLER" 2>/dev/null
python3 -I libs/azci/analysis/measure_table.py "$OUT/records.jsonl" "$OUT/table" \
  --machine "$OUT/machine.json" --mem "$OUT/mem.txt" --phases "$OUT/phases.txt" | cut -c1-240
gzip -f "$OUT/records.jsonl" "$OUT/mem.txt"
ls -l "$OUT" "$OUT/table"
