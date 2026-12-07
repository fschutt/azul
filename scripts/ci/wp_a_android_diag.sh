#!/usr/bin/env bash
# wp_a_android_diag.sh: why does AzMeet show no first frame on the emulator? One runner job, the same engine tree, three sessions
# (each: the QA library of the app, the app, an emulator, the start with AZ_LOG=info; a start that fails keeps its logcat and the
# threads of its process, scripts/ci/mobile_e2e.py):
#   1. AzMeet as the branch has it;
#   2. AzMeet's app code of origin/master on the SAME engine (only examples/azul-meet is checked out from master): did the app start
#      before the refactor on this engine?
#   3. AzCalendar of the branch, only when 2 fails too (then the engine is the suspect and a second app says whether it is every app).
#
#   scripts/remote.sh run <full sha> ubuntu-22.04 'bash scripts/ci/wp_a_android_diag.sh' --codegen \
#       --artifacts $'demo-out/qa-diag-*/**\n!demo-out/qa-diag-*/**/*.mp4'
set -uo pipefail
export AZ_QA_EXTRA_ENV="${AZ_QA_EXTRA_ENV:-AZ_LOG=info}"

session() { # <folder name> <App> <e2e lib> <scenario file>
  bash scripts/ci/wp_a_phone_job.sh android "$2" "$3" "$4"
  mv "demo-out/qa-e2e-$(printf '%s' "$2" | tr 'A-Z' 'a-z')" "demo-out/qa-$1"
}

# whether the e2e session of <folder> ended ok (its qa.json says so at the top level)
session_ok() { # <folder name>
  python3 - "demo-out/qa-$1/swiftshader_indirect/e2e/qa.json" <<'PY'
import json, sys
try:
    sys.exit(0 if json.load(open(sys.argv[1])).get("ok") else 1)
except Exception:
    sys.exit(1)
PY
}

session diag-1-azmeet-branch AzMeet mobile-e2e-iroh examples/azul-meet/e2e/meet_sizes.json
git fetch --quiet origin master
git checkout --quiet FETCH_HEAD -- examples/azul-meet
session diag-2-azmeet-master AzMeet mobile-e2e-iroh examples/azul-meet/e2e/meet_sizes.json
if ! session_ok diag-2-azmeet-master; then
  git checkout --quiet HEAD -- examples/azul-meet
  session diag-3-azcalendar AzCalendar mobile-e2e examples/azul-calendar/e2e/calendar_sizes.json
fi
for f in demo-out/qa-diag-*; do
  echo "=== $f: ok=$(session_ok "${f#demo-out/qa-}" && echo yes || echo no)"
done
exit 0
