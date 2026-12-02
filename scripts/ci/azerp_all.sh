#!/usr/bin/env bash
# azerp_all.sh: the gate of AzERP (scripts/ci/azerp_gate.sh), the host job (scripts/ci/azerp_host.sh: the desktop QA build, the scenario files, the
# flows) and, on request, the two end-to-end drivers of the other apps that use the DataTable (AzDashboard, AzMonitor) in ONE runner job: one
# wait in the queue, one build cache. The exit code is 0 only when every part that ran passed.
#
#   scripts/remote.sh run <full sha> ubuntu-22.04 'bash scripts/ci/azerp_all.sh' --codegen \
#     --artifacts '*.txt
# api.json
# api.diff
# demo-out/azerp/**/*.png
# demo-out/azerp/*.txt
# demo-out/drivers/*.txt
# demo-out/results/*'
#
# AZERP_GATE names the gate's steps (default: the engine's tests and clippy, autofix - api.json before the app compiles against it -, check, apps,
# apps_clippy, doc_check), AZERP_ONLY the host's (default: build, scenarios, flows); `none` skips the part. The artifacts include api.json and
# api.diff: what the autofix step made of api.json is what the branch commits.
#
# AZERP_DRIVERS=1 adds the drivers: the QA builds of AzDashboard and AzMonitor (the engine's debug server linked in), then
# scripts/azdashboard_e2e.py and scripts/azmonitor_e2e.py, each with its own exit code and its log in demo-out/drivers/<app>.txt. They are not in
# the CI matrix; they read the DataTable's DOM (its header and rows are the DOM of the table's VirtualView), so whoever changes that shape runs them.
# A drivers-only job: AZERP_GATE=none AZERP_ONLY=none AZERP_DRIVERS=1.
# AZERP_TEST_APPS='AzERP AzDashboard AzMonitor' also runs the unit tests of the other two apps that use the DataTable (the gate's `apps` step).
set -uo pipefail
# a runner is disposable: the room the debug builds of the gate and the QA build of the host both need
if [ "${GITHUB_ACTIONS:-}" = "true" ]; then
  sudo rm -rf /usr/share/dotnet /opt/ghc /usr/local/.ghcup /opt/hostedtoolcache/CodeQL /usr/local/lib/android 2>/dev/null || true
fi

gate=0
if [ "${AZERP_GATE:-}" != "none" ]; then
  AZERP_GATE="${AZERP_GATE:-engine_tests,engine_clippy,autofix,check,apps,apps_clippy,doc_check}" bash scripts/ci/azerp_gate.sh
  gate=$?
fi

host=0
if [ "${AZERP_ONLY:-}" != "none" ]; then
  AZERP_ONLY="${AZERP_ONLY:-build,scenarios,flows}" bash scripts/ci/azerp_host.sh
  host=$?
fi

drivers=0
if [ "${AZERP_DRIVERS:-}" = "1" ]; then
  mkdir -p demo-out/drivers
  # The manifest has no QA variant for these two apps (their drivers were run by hand on a developer's machine, scripts/azdashboard_e2e.py): this
  # job's own checkout - a runner's, never a developer's - says they have, for this build only; nothing is committed.
  python3 - <<'PY'
path = "scripts/demo_apps.toml"
text = open(path, encoding="utf-8").read()
for package in ("AzDashboard", "AzMonitor"):
    line = 'package = "%s"\n' % package
    assert text.count(line) == 1, package
    text = text.replace(line, line + "e2e = true\n")
open(path, "w", encoding="utf-8").write(text)
PY
  # the QA variants of the two apps (the shipped dist features plus the engine's debug server), linked against the QA library
  bash scripts/ci/desktop_e2e_build.sh linux AzDashboard AzMonitor 2>&1 | tee demo-out/drivers/build.txt
  if [ "${PIPESTATUS[0]}" -ne 0 ]; then
    drivers=1
  else
    for app in dashboard monitor; do
      case "$app" in
        dashboard) bin=demo-out/apps/AzDashboard-e2e-linux ;;
        monitor) bin=demo-out/apps/AzMonitor-e2e-linux ;;
      esac
      echo "=== driver $app: $bin"
      timeout 1200 python3 "scripts/az${app}_e2e.py" --bin "$bin" --out "demo-out/drivers/$app" --keep > "demo-out/drivers/$app.txt" 2>&1
      code=$?
      tail -25 "demo-out/drivers/$app.txt"
      echo "=== driver $app: exit $code"
      [ "$code" -eq 0 ] || drivers=1
    done
  fi
fi

echo "GATE $gate HOST $host DRIVERS $drivers"
[ "$gate" -eq 0 ] && [ "$host" -eq 0 ] && [ "$drivers" -eq 0 ]
