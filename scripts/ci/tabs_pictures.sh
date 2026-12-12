#!/usr/bin/env bash
# tabs_pictures.sh: the host pictures of the tab strip in one job: api.json by autofix (the new API), the desktop QA build of AzWidgets
# (the shipped library plus the debug server and the e2e executor, scripts/ci/desktop_e2e_build.sh) over the new bindings, and the
# scenarios of this work with take_screenshot (a CPU render of the window at rest) in a Pixel 8 / iPhone band.
#
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/ci/tabs_pictures.sh' --artifacts 'api.json
#   api.diff
#   demo-out/tabs-shots/**
#   demo-out/e2e-tabs/**
#   demo-out/results/*.json'
#
# Steps do not stop each other; the last lines are one `STEP <name> <exit>` each, the exit code is 0 only when all passed.
set -uo pipefail
names=()
codes=()
step() {
  local name="$1"
  shift
  echo "=== STEP $name: $* ==="
  "$@"
  local code=$?
  names+=("$name")
  codes+=("$code")
  echo "=== STEP $name: exit $code ==="
  return 0
}

# 1. api.json for the new API: the autofix step of the gate (twice, the second must change nothing)
step autofix env TABS_ONLY=autofix bash scripts/ci/tabs_gate.sh
# 2. the bindings of that api.json (the demo library does not build without them, and the examples lint of `azul-doc check` reads
#    them: the build cache of the runner keeps a target/codegen of an OLDER api.json, which made the guide's new calls look missing)
step codegen cargo run -r -p azul-doc -- codegen all
# 3. azul-doc's own checks of that api.json (the double-drop invariant, the guide's links and example calls)
step doc_check cargo run -r -p azul-doc -- check
step doc_check_layout cargo run -r -p azul-doc -- check layout
# 4. the QA build of AzWidgets over them: lib.desktop-e2e and AzWidgets-e2e-linux
step build bash scripts/ci/desktop_e2e_build.sh linux AzWidgets
# 5. the scenarios, headless (AZ_BACKEND=headless is the matrix's own), every take_screenshot copied to AZ_E2E_SHOT_DIR (one
#    folder per scenario file: the shots are numbered in capture order from 1 in each run of the app)
mkdir -p demo-out/tabs-shots/host demo-out/tabs-shots/phone demo-out/e2e-tabs
matrix="python3 scripts/ci/e2e_matrix.py desktop --repo . --bin AzWidgets=demo-out/apps/AzWidgets-e2e-linux"
step scenarios_plain $matrix --only tab_touch.json --out demo-out/e2e-tabs/plain
step scenarios_host env AZ_E2E_SHOT_DIR="$PWD/demo-out/tabs-shots/host" $matrix --only tab_touch_pictures --out demo-out/e2e-tabs/host
step scenarios_phone env AZ_E2E_SHOT_DIR="$PWD/demo-out/tabs-shots/phone" $matrix --only tab_touch_phone --out demo-out/e2e-tabs/phone
# the pills that do not fit: dragged along the lanes (the fade at their ends), at the phone's own size and resized from a desktop
mkdir -p demo-out/tabs-shots/overflow-pictures demo-out/tabs-shots/overflow-phone
step scenarios_overflow env AZ_E2E_SHOT_DIR="$PWD/demo-out/tabs-shots/overflow-pictures" $matrix --only tab_overflow_pictures --out demo-out/e2e-tabs/overflow
step scenarios_overflow_phone env AZ_E2E_SHOT_DIR="$PWD/demo-out/tabs-shots/overflow-phone" $matrix --only tab_overflow_phone --out demo-out/e2e-tabs/overflow-phone
# the window's chevron: a click folds the content of the tabs away and the next one shows it again
mkdir -p demo-out/tabs-shots/toggle
step scenarios_toggle env AZ_E2E_SHOT_DIR="$PWD/demo-out/tabs-shots/toggle" $matrix --only tab_content_toggle --out demo-out/e2e-tabs/toggle
# the desktop's row of buttons that is longer than its box: a fixed box on the leather with the row inside, which scrolls
mkdir -p demo-out/tabs-shots/desktop-row
step scenarios_desktop_row env AZ_E2E_SHOT_DIR="$PWD/demo-out/tabs-shots/desktop-row" $matrix --only tab_desktop_row --out demo-out/e2e-tabs/desktop-row
# the ribbon's own row of buttons that is longer than its box (between the application button and the end of its row), and the
# ribbon in the status bar's band on a Pixel 8: a tab clicked keeps its row laid out
mkdir -p demo-out/tabs-shots/ribbon-row demo-out/tabs-shots/ribbon-band
step scenarios_ribbon_row env AZ_E2E_SHOT_DIR="$PWD/demo-out/tabs-shots/ribbon-row" $matrix --only tab_ribbon_row --out demo-out/e2e-tabs/ribbon-row
step scenarios_ribbon_band env AZ_E2E_SHOT_DIR="$PWD/demo-out/tabs-shots/ribbon-band" $matrix --only tab_ribbon_band --out demo-out/e2e-tabs/ribbon-band
# the ribbon's groups and the tab pills at the system's text size of 1.0 / 1.3 / 2.0 (the caption stays under the labels)
mkdir -p demo-out/tabs-shots/text-scale
step scenarios_text_scale env AZ_E2E_SHOT_DIR="$PWD/demo-out/tabs-shots/text-scale" $matrix --only tab_text_scale --out demo-out/e2e-tabs/text-scale
# a button that changes kind, frame by frame (the label must read at every one)
mkdir -p demo-out/tabs-shots/label-frames
step scenarios_label_frames env AZ_E2E_SHOT_DIR="$PWD/demo-out/tabs-shots/label-frames" $matrix --only tab_label_frames --out demo-out/e2e-tabs/label-frames
# the matrix exits 0 on a FAIL verdict: read them
step verdicts python3 scripts/ci/tabs_verdicts.py demo-out/e2e-tabs
# 6. the source gates of the dll (the shells read the window flags this work added)
step srcgate cargo test -p azlin-srcgate --no-fail-fast

echo
bad=0
for i in "${!names[@]}"; do
  echo "STEP ${names[$i]} ${codes[$i]}"
  [ "${codes[$i]}" -eq 0 ] || bad=1
done
ls -la demo-out/tabs-shots/host demo-out/tabs-shots/phone 2>/dev/null | head -50
exit "$bad"
