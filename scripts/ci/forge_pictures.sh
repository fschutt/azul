#!/usr/bin/env bash
# forge_pictures.sh: the scenarios and the pictures of the repository's page in AzDrive: the desktop QA build of AzDrive (the shipped
# library plus the debug server and the e2e executor, scripts/ci/desktop_e2e_build.sh) and the scenario files
# examples/azul-drive/e2e/forge.json (a desktop window) and forge_phone.json (the phone's form at 412 x 915). Every take_screenshot lands
# numbered in capture order in demo-out/forge-shots/<file stem>.
#
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/ci/forge_pictures.sh' --codegen --artifacts 'demo-out/forge-shots/**
#   demo-out/forge-logs/**'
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
mkdir -p demo-out/forge-shots demo-out/forge-logs
bin=demo-out/apps/AzDrive-e2e-linux
step scenarios env AZ_E2E_SHOT_DIR="$PWD/demo-out/forge-shots" AZDRIVE_E2E_LOGS="$PWD/demo-out/forge-logs" \
  sh examples/azul-drive/scripts/e2e_redesign.sh "$bin" forge.json forge_phone.json

echo
bad=0
for i in "${!names[@]}"; do
  echo "STEP ${names[$i]} ${codes[$i]}"
  [ "${codes[$i]}" -eq 0 ] || bad=1
done
find demo-out/forge-shots -type f 2>/dev/null | sort | head -80
exit "$bad"
