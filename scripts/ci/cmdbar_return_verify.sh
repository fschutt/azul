#!/usr/bin/env bash
# WIP verification (DELETE before landing): the popup's Return runs the command.
#   1. the rules test with the fix passes, and fails when the state closes the popup itself (the old behavior);
#   2. the two scenarios WP-B marked `expect: fail` (AzTasks, AzNotes) now pass (XPASS), and AzDrive's Enter scenarios assert the effect.
#   scripts/remote.sh run <sha> ubuntu-22.04 'bash scripts/ci/cmdbar_return_verify.sh' --codegen
set -uo pipefail
rules=examples/azul-appkit/src/command_bar_rules.rs
echo "=== rules test with the fix"
cargo test -p azul-appkit --lib command_bar_rules 2>&1 | grep -E "^test result|^test .*(FAILED|failed)|panicked|error(\[|:)" | head -20
cp "$rules" /tmp/rules.fixed
python3 - <<'PY'
p = "examples/azul-appkit/src/command_bar_rules.rs"
s = open(p).read()
old = "                self.defer(other);\n                PopupKey::Dismiss"
assert old in s
open(p, "w").write(s.replace(old, "                self.defer(other);\n                self.close_popup();\n                PopupKey::Dismiss", 1))
PY
echo "=== rules test with the old behavior (the state closes the popup itself)"
cargo test -p azul-appkit --lib command_bar_rules 2>&1 | grep -E "^test result|^test .*(FAILED|failed)|panicked|error(\[|:)" | head -20
cp /tmp/rules.fixed "$rules"
git diff --stat -- "$rules" | tail -1

bash scripts/ci/desktop_e2e_build.sh linux AzTasks AzNotes AzDrive || { echo "the desktop QA build failed"; exit 3; }
for pair in \
  "AzTasks examples/azul-tasks/e2e/tasks_desktop_export_goes_to_the_share_sheet.json" \
  "AzNotes examples/azul-notes/e2e/notes_desktop_notebooks.json"; do
  set -- $pair
  app=$1
  f=$2
  h=$(mktemp -d)
  HOME=$h AZ_E2E="$PWD/$f" AZ_BACKEND=headless AZ_LOG=off AZ_E2E_SHOT_DIR="$h/shots" timeout 600 "demo-out/apps/$app-e2e-linux" >"$h/log.txt" 2>&1
  echo "=== $app exit $?"
  sed 's/\x1b\[[0-9;]*m//g' "$h/log.txt" | grep -a -E "AZAPP_COMMAND|^test |test result|XFAIL|XPASS|FAIL|assert" | cut -c1-260 | head -30
done
logs=$(mktemp -d)
AZDRIVE_E2E_LOGS="$logs" sh examples/azul-drive/scripts/e2e_redesign.sh demo-out/apps/AzDrive-e2e-linux cmdbar.json cmdbar_phone.json cmdbar_enter.json cmdbar_enter_phone.json || true
echo "=== AzDrive cmdbar"
for f in cmdbar cmdbar_phone cmdbar_enter cmdbar_enter_phone; do
  sed 's/\x1b\[[0-9;]*m//g' "$logs/$f.log" | grep -a -E "AZAPP_COMMAND|^test |test result|FAIL" | cut -c1-260 | head -20
done
exit 0
