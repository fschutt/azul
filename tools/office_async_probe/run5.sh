#!/usr/bin/env bash
# run5.sh: the landing tree after the scenario fixes of job 6, a targeted run (no pictures of the other scenarios): the document apps' check,
# clippy, the real libazul and the unit tests, then only the open scenarios of the three apps (real waits, not the engine clock) with the
# data folder of the sample.
#   scripts/remote.sh run ci-wip/office-async ubuntu-22.04 'bash tools/office_async_probe/run5.sh' --codegen --artifacts $'office-async-out/**'
set -uo pipefail
ROOT="$PWD"; OUT="$ROOT/office-async-out"
mkdir -p "$OUT"
echo "##### STAGE 1 check, clippy, lib, tests: $(date -u +%H:%M:%S)"
DOCAPPS_ONLY=check,clippy,lib,tests timeout 4500 bash scripts/ci/docapps_gate.sh > "$OUT/docapps.log" 2>&1
echo "gate exit $?"
grep -E '^(STEP|=== STEP .*: exit)' "$OUT/docapps.log" | tee "$OUT/steps.txt"
grep -nE '^error|panicked at|test .* FAILED|^---- ' "$OUT/docapps.log" | head -40
cp -f ./tests-*.txt "$OUT/" 2>/dev/null
echo "##### STAGE 2 the open scenarios: $(date -u +%H:%M:%S)"
LINK="$ROOT/docapps-link"
export AZ_LINK_PATH="$LINK" LD_LIBRARY_PATH="$LINK${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
cargo build --keep-going -p AzWriter -p AzSheets -p AzShow 2>&1 | grep -E "^(error|warning: unused)|-->|Finished" | head -40
status=0
for pair in AzWriter:azul-writer AzSheets:azul-sheets AzShow:azul-show; do
  app="${pair%%:*}"; folder="${pair##*:}"
  bin="$ROOT/target/debug/$app"
  [ -x "$bin" ] || { echo "no binary for $app"; status=1; continue; }
  for file in examples/"$folder"/e2e/*_open_*.json examples/"$folder"/e2e/sheets_office_excel.json; do
    [ -e "$file" ] || continue
    stem="$(basename "$file" .json)"
    data="$(mktemp -d)"; mkdir -p "$OUT/$stem"
    start=$(date +%s)
    AZ_E2E="$ROOT/$file" AZ_E2E_SHOT_DIR="$OUT/$stem" AZ_BACKEND=headless AZ_LOG=off AZLIN_CONFIG=off \
      timeout 300 "$bin" --data-dir "$data" --sample > "$OUT/$stem.txt" 2>&1
    code=$?
    echo "=== scenario $stem exit $code ($(( $(date +%s) - start )) s)"
    grep -E "^test |^---- |test result|step [0-9]+: " "$OUT/$stem.txt" | head -20 | cut -c1-300
    [ "$code" = 0 ] || status=1
  done
done
echo "scenarios status $status"
echo "=== DONE: $(date -u +%H:%M:%S)"
ls -la "$OUT" | head -60
