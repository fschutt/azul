#!/usr/bin/env bash
# wp_a_phone_job.sh <android|ios> <App> <e2e lib> "<scenario file>" [audit]: ONE runner job of the phone pictures of an app of WP-A.
#
#   scripts/remote.sh run <full sha> ubuntu-22.04 'bash scripts/ci/wp_a_phone_job.sh android AzCalendar mobile-e2e examples/azul-calendar/e2e/calendar_phone.json audit' --codegen \
#       --artifacts $'demo-out/qa-*/**\n!demo-out/qa-*/**/*.mp4\ndemo-out/results/*'
#   scripts/remote.sh run <full sha> macos-15 'bash scripts/ci/wp_a_phone_job.sh ios AzMeet mobile-e2e-iroh examples/azul-meet/e2e/meet_phone.json' --codegen --artifacts '...'
#
# The QA library is the app's `e2e_lib` of scripts/demo_apps.toml (`mobile-e2e`, `mobile-e2e-iroh` for AzMeet): scripts/ci/e2e_job.sh and
# audit_job.sh take it from AZ_E2E_LIB. Android with `audit`: the phone-fit audit first (portrait, landscape, the layout audit with its
# tap targets under 48 dp), then the scenario file through the debug server (the pictures of its take_screenshot steps, the verdict of
# every test); the two sessions keep their own folders, demo-out/qa-audit-<app> and demo-out/qa-e2e-<app>. iOS: the scenario file only.
set -uo pipefail
platform="${1:?android or ios}"
app="${2:?an app of the manifest}"
lib="${3:?the e2e_lib of the app: mobile-e2e or mobile-e2e-iroh}"
files="${4:?the scenario file}"
audit="${5:-}"
export AZ_E2E_LIB="$lib"
lower="$(printf '%s' "$app" | tr 'A-Z' 'a-z')"
if [ "$platform" = android ] && [ "$audit" = audit ]; then
  bash scripts/ci/audit_job.sh android "$app"
  mv demo-out/qa-audit "demo-out/qa-audit-$lower"
fi
bash scripts/ci/e2e_job.sh "$platform" "$app" "$files"
mv demo-out/qa-e2e "demo-out/qa-e2e-$lower"
exit 0
