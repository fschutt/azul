#!/usr/bin/env bash
# WIP diagnostic (DELETE before landing): what the popup's Return does in AzTasks, AzNotes and AzDrive.
#   scripts/remote.sh run <sha> ubuntu-22.04 'bash scripts/ci/cmdbar_return_diag.sh' --codegen
set -uo pipefail
bash scripts/ci/desktop_e2e_build.sh linux AzTasks AzNotes AzDrive || { echo "the desktop QA build failed"; exit 3; }
for pair in \
  "AzTasks examples/azul-tasks/e2e/tasks_desktop_export_goes_to_the_share_sheet.json" \
  "AzNotes examples/azul-notes/e2e/notes_desktop_notebooks.json"; do
  set -- $pair
  app=$1
  f=$2
  h=$(mktemp -d)
  HOME=$h AZ_E2E="$PWD/$f" AZ_BACKEND=headless AZ_LOG=debug AZ_E2E_SHOT_DIR="$h/shots" timeout 600 "demo-out/apps/$app-e2e-linux" >"$h/log.txt" 2>&1
  echo "=== $app exit $?"
  grep -a -E "\[bar-diag\]|AZAPP_COMMAND|\[transient\]|test result|XFAIL|XPASS|FAIL" "$h/log.txt" | cut -c1-260 | head -70
done
logs=$(mktemp -d)
AZ_LOG=debug AZDRIVE_E2E_LOGS="$logs" sh examples/azul-drive/scripts/e2e_redesign.sh demo-out/apps/AzDrive-e2e-linux cmdbar.json || true
echo "=== AzDrive cmdbar.json"
grep -a -E "\[bar-diag\]|AZAPP_COMMAND|\[transient\]" "$logs/cmdbar.log" | cut -c1-260 | head -70
exit 0
