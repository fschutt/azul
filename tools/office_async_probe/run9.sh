#!/usr/bin/env bash
# run9.sh: the landing tree (run5), the layout tests of the accessibility dump (stage 1b) and, last, AzWriter with a document of 6,000 paragraphs (informational)
# was run5.sh: a targeted run (no pictures of the other scenarios): the document apps' check,
# clippy, the real libazul and the unit tests, then only the open scenarios of the three apps (real waits, not the engine clock) with the
# data folder of the sample.
#   scripts/remote.sh run ci-wip/office-async ubuntu-22.04 'bash tools/office_async_probe/run9.sh' --codegen --artifacts $'office-async-out/**'
set -uo pipefail
ROOT="$PWD"; OUT="$ROOT/office-async-out"
mkdir -p "$OUT"
echo "##### STAGE 1 check, clippy, lib, tests: $(date -u +%H:%M:%S)"
DOCAPPS_ONLY=check,clippy,lib,tests timeout 4500 bash scripts/ci/docapps_gate.sh > "$OUT/docapps.log" 2>&1
echo "gate exit $?"
grep -E '^(STEP|=== STEP .*: exit)' "$OUT/docapps.log" | tee "$OUT/steps.txt"
grep -nE '^error|panicked at|test .* FAILED|^---- ' "$OUT/docapps.log" | head -40
cp -f ./tests-*.txt "$OUT/" 2>/dev/null
echo "##### STAGE 1b the layout tests of the accessibility dump: $(date -u +%H:%M:%S)"
timeout 3000 cargo test -p azul-layout --test all -- a_dump_of_a_big_accessibility_tree a_screen_reader_walks_the_tree_both_ways the_accessibility_tree_has_one_unit_when_the_density_changes a_box_that_pushes_a_list_down_sends_assistive_technology_one_node > "$OUT/tests-layout-a11y.txt" 2>&1
echo "layout a11y tests exit $?"
grep -E "^test |test result|^error" "$OUT/tests-layout-a11y.txt" | tail -40
echo "##### STAGE 2 the open scenarios: $(date -u +%H:%M:%S)"
LINK="$ROOT/docapps-link"
export AZ_LINK_PATH="$LINK" LD_LIBRARY_PATH="$LINK${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
cargo build --keep-going -p AzWriter -p AzSheets 2>&1 | grep -E "^(error|warning: unused)|-->|Finished" | head -40
status=0
for pair in AzWriter:azul-writer AzSheets:azul-sheets; do   # AzShow landed (dc5bf1b7d5), its scenarios were green in run 12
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
echo "##### STAGE 3 AzWriter, 6,000 paragraphs, stacks after the import: $(date -u +%H:%M:%S)"
mkdir -p "$OUT/writer_6k_shots"
data="$(mktemp -d)"
AZ_E2E="$ROOT/tools/office_async_probe/writer_open_6k_probe.json" AZ_E2E_SHOT_DIR="$OUT/writer_6k_shots" AZ_BACKEND=headless AZ_LOG=off AZLIN_CONFIG=off \
  timeout 240 "$ROOT/target/debug/AzWriter" --data-dir "$data" --sample > "$OUT/writer_6k_run.txt" 2>&1 &
runner=$!
( sudo apt-get install -y -qq gdb ) >/dev/null 2>&1 || true
for _ in $(seq 1 120); do grep -q AZWRITER_IMPORTED "$OUT/writer_6k_run.txt" 2>/dev/null && break; sleep 1; done
echo "imported line seen at $(date -u +%H:%M:%S)" | tee "$OUT/writer_6k_gdb.txt"
for at in 4 10 25 60 90; do
  sleep "$at"
  pid="$(pgrep -n AzWriter || true)"
  echo "--- $(date -u +%H:%M:%S) pid ${pid:-none}" | tee -a "$OUT/writer_6k_gdb.txt"
  [ -n "$pid" ] || continue
  ps -o pid,etimes,rss,pcpu,nlwp -p "$pid" | tee -a "$OUT/writer_6k_gdb.txt"
  sudo gdb -p "$pid" -batch -ex "thread apply all bt 40" >> "$OUT/writer_6k_gdb.txt" 2>&1
done
wait "$runner"; echo "writer 6k run exit $?"
grep -vE "^\[azul\]\[font\]" "$OUT/writer_6k_run.txt" | tail -25 | cut -c1-240
echo "scenarios status $status"
echo "=== DONE: $(date -u +%H:%M:%S)"
ls -la "$OUT" | head -60
