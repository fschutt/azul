#!/usr/bin/env bash
# cmdbar_pictures.sh: the scenarios and the pictures of the shared search / command bar in AzDrive: the desktop QA build of AzDrive
# (the shipped library plus the debug server and the e2e executor, scripts/ci/desktop_e2e_build.sh) and the scenario files
# examples/azul-drive/e2e/cmdbar*.json (a desktop window, the phone's form at 412 x 915, the system's text size 2.0), plus the two
# redesign files that type into the bar. Every take_screenshot lands numbered in capture order in demo-out/cmdbar-shots/<file stem>.
#
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/ci/cmdbar_pictures.sh' --codegen --artifacts 'demo-out/cmdbar-shots/**
#   demo-out/cmdbar-logs/**'
#
# Steps do not stop each other; the last lines are one `STEP <name> <exit>` each, the exit code is 0 only when all passed.
set -uo pipefail
names=()
codes=()
step() {
  local name="$1"
  shift
  echo "=== STEP $name: $*"
  "$@"
  local code=$?
  names+=("$name")
  codes+=("$code")
  echo "=== STEP $name: exit $code"
  return 0
}

step build bash scripts/ci/desktop_e2e_build.sh linux AzDrive
mkdir -p demo-out/cmdbar-shots demo-out/cmdbar-logs
bin=demo-out/apps/AzDrive-e2e-linux
step scenarios env AZ_E2E_SHOT_DIR="$PWD/demo-out/cmdbar-shots" AZDRIVE_E2E_LOGS="$PWD/demo-out/cmdbar-logs" \
  sh examples/azul-drive/scripts/e2e_redesign.sh "$bin" cmdbar.json cmdbar_phone.json cmdbar_text_size.json cmdbar_enter.json cmdbar_enter_phone.json cmdbar_popup.json cmdbar_popup_phone.json cmdbar_results.json cmdbar_results_phone.json cmdbar_escape.json cmdbar_escape_phone.json
step redesign env AZ_E2E_SHOT_DIR="$PWD/demo-out/cmdbar-shots" AZDRIVE_E2E_LOGS="$PWD/demo-out/cmdbar-logs" \
  sh examples/azul-drive/scripts/e2e_redesign.sh "$bin" redesign.json redesign_sizes.json

echo
bad=0
for i in "${!names[@]}"; do
  echo "STEP ${names[$i]} ${codes[$i]}"
  [ "${codes[$i]}" -eq 0 ] || bad=1
done
find demo-out/cmdbar-shots -type f 2>/dev/null | sort | head -80
exit "$bad"
