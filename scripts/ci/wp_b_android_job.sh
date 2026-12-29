#!/usr/bin/env bash
# wp_b_android_job.sh "<App> [<App> ...]": ONE runner job for the apps of WP-B on the Android emulator. The phone library and the QA variants of ALL the apps are built ONCE; then, per app:
#   the e2e SESSION: the scenario files that run on android (scripts/ci/wp_b_device_files.py), each through the debug server - demo-out/qa-e2e/<App>/**/logs/scenario-<stem>-shot-NNN.png;
#   the AUDIT session: the phone-fit audit with real touches, the dark mode, the keyboard and the app's own script (AzNotes: notes) - demo-out/qa-audit/<App>/;
#   the matrix session once per SYSTEM TEXT SIZE (1.0, 1.3, 2.0: the scenario files whose path holds `text_size`) - demo-out/qa-textsize/<App>/;
#   the OPEN session (AzNotes, AzContacts): WP-F's ShareLab plays another app and sends the app a file with a VIEW / SEND, while it runs and as the request that
#   STARTS it (wp_b_android_open_proof.py: the manifest's intent filters, the open handler, the pending request) - demo-out/qa-open/<App>/.
#   scripts/remote.sh run <full sha> ubuntu-22.04 'bash scripts/ci/wp_b_android_job.sh "AzNotes AzContacts AzTasks"' --codegen \
#     --artifacts $'demo-out/qa-e2e/**\ndemo-out/qa-audit/**\ndemo-out/qa-textsize/**\ndemo-out/qa-open/**\ndemo-out/results/*\n!demo-out/**/*.mp4'
set -uxo pipefail
apps="${1:?the apps of the manifest, space separated, e.g. \"AzNotes AzContacts AzTasks\"}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
target=x86_64-linux-android; col=android-x86_64
mkdir -p demo-out/libs demo-out/apps demo-out/results
python3 scripts/demo_apps.py plan --e2e | tee demo-out/plan.txt
if [ "${GITHUB_ACTIONS:-}" = "true" ]; then
  sudo rm -rf /usr/share/dotnet /opt/ghc /usr/local/.ghcup /opt/hostedtoolcache/CodeQL 2>/dev/null || true
  python3 -c 'import tomllib' 2>/dev/null || python3 -m pip install --quiet --user tomli==2.2.1 || exit 1
fi
export ANDROID_HOME="${ANDROID_HOME:-/usr/local/lib/android/sdk}"
SDKM="$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager"
yes | "$SDKM" --licenses >/dev/null 2>&1 || true
. "$here/sdk_install.sh"
az_sdk_install "$SDKM" "ndk;27.0.12077973" "build-tools;34.0.0" "platforms;android-34" || { echo "SDK INSTALL FAILED"; exit 3; }
export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/27.0.12077973"
export JAVA_HOME="${JAVA_HOME_17_X64:-${JAVA_HOME:-}}"
rustup target add "$target"
features="$(python3 scripts/demo_apps.py features "$col" mobile-e2e)"
echo "FEATURES mobile-e2e: $features"
bash scripts/demo_lib.sh android "$target" "$features" "demo-out/libs/demolib-$col-mobile-e2e" || { echo "LIB mobile-e2e FAILED"; exit 3; }
python3 scripts/demo_build.py android --target "$target" --apps "$apps" --libs demo-out/libs --out demo-out/apps --results demo-out/results --variant mobile-e2e || echo "demo_build.py returned non-zero"
ls -la demo-out/apps
for app in $apps; do
  apk="$(ls demo-out/apps/"$app"-e2e-$col.apk 2>/dev/null | head -n 1)"
  [ -n "$apk" ] || { echo "no e2e APK of $app"; continue; }
  files="$(python3 "$here/wp_b_device_files.py" "$app" android)"
  echo "SCENARIOS $app: $files"
  if [ -n "$files" ]; then
    AZ_QA_SCENARIOS="$files" AZ_QA_FRESH_APP=1 timeout 3000 bash "$here/android_qa.sh" "demo-out/qa-e2e/$app" "$apk" swiftshader_indirect "$app e2e" e2e
    echo "SESSION e2e $app: exit $?"
  fi
  timeout 3300 bash "$here/android_qa.sh" "demo-out/qa-audit/$app" "$apk" swiftshader_indirect "$app audit" audit
  echo "SESSION audit $app: exit $?"
  AZ_QA_TEXT_SIZES="${AZ_QA_TEXT_SIZES:-1.0 1.3 2.0}" AZ_QA_MATRIX_ONLY=text_size timeout 3000 bash "$here/android_qa.sh" "demo-out/qa-textsize/$app" "$apk" swiftshader_indirect "$app text size" matrix
  echo "SESSION text size $app: exit $?"
  case "$app" in
    AzNotes|AzContacts)
      AZ_PROBE_PY="$here/wp_b_android_open_proof.py" timeout 1500 bash "$here/android_probe.sh" "demo-out/qa-open/$app" "$apk"
      echo "SESSION open with $app: exit $?" ;;
  esac
done
exit 0
