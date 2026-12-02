#!/usr/bin/env bash
# wp_b_ios_job.sh "<App> [<App> ...]": ONE macOS runner job for the apps of WP-B on the iOS Simulator. The phone library and the QA variants of ALL the apps are built ONCE; then, per app:
#   the e2e SESSION: the scenario files that run on ios (scripts/ci/wp_b_device_files.py), each through the debug server (the engine's frames are the pictures) - demo-out/qa-e2e/<App>/;
#   the matrix session once per SYSTEM TEXT SIZE on the same Simulator (`simctl ui content_size`; iOS body text 17 pt at `large`, 23 pt at `extra-extra-extra-large` = x1.35 and 33 pt at
#   `accessibility-large` = x1.9: the 1.0 / 1.3 / 2.0 of the brief): the scenario files whose path holds `text_size` - demo-out/qa-textsize/<App>/.
#   scripts/remote.sh run <full sha> macos-15 'bash scripts/ci/wp_b_ios_job.sh "AzNotes AzContacts AzTasks"' --codegen \
#     --artifacts $'demo-out/qa-e2e/**\ndemo-out/qa-textsize/**\ndemo-out/results/*\n!demo-out/**/*.mp4'
set -uxo pipefail
apps="${1:?the apps of the manifest, space separated, e.g. \"AzNotes AzContacts AzTasks\"}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
target=aarch64-apple-ios-sim
mkdir -p demo-out/libs demo-out/apps demo-out/results
python3 scripts/demo_apps.py plan --e2e | tee demo-out/plan.txt
rustup target add "$target"
features="$(python3 scripts/ci/plan_lib_features.py demo-out/plan.txt libs_ios mobile-e2e ios-sim)" || exit 3
echo "FEATURES mobile-e2e: $features"
bash scripts/demo_lib.sh ios "$target" "$features" "demo-out/libs/demolib-ios-sim-mobile-e2e" || { echo "LIB mobile-e2e FAILED"; exit 3; }
python3 scripts/demo_build.py ios --target "$target" --apps "$apps" --libs demo-out/libs --out demo-out/apps --results demo-out/results --variant mobile-e2e || echo "demo_build.py returned non-zero"
ls -la demo-out/apps
sizes="${AZ_QA_TEXT_SIZES:-large extra-extra-extra-large accessibility-large}"
for app in $apps; do
  zip="$(ls demo-out/apps/"$app"-e2e-ios-sim*.zip 2>/dev/null | head -n 1)"
  [ -n "$zip" ] || { echo "no e2e Simulator app of $app"; continue; }
  files="$(python3 "$here/wp_b_device_files.py" "$app" ios)"
  echo "SCENARIOS $app: $files"
  if [ -n "$files" ]; then
    AZ_QA_SCENARIOS="$files" AZ_QA_FRESH_APP=1 bash "$here/ios_qa.sh" "demo-out/qa-e2e/$app" "$zip" "$app e2e" e2e
    echo "SESSION e2e $app: exit $?"
  fi
  AZ_QA_TEXT_SIZES="$sizes" AZ_QA_MATRIX_ONLY=text_size AZ_QA_MATRIX_APPS="$zip" bash "$here/ios_qa.sh" "demo-out/qa-textsize/$app" "$zip" "$app text size" matrix
  echo "SESSION text size $app: exit $?"
done
exit 0
