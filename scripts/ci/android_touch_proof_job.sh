#!/usr/bin/env bash
# android_touch_proof_job.sh: ONE runner job: a real finger on the Pixel 8 profile of the emulator, against the tree the job runs in.
# It proves what `Android: a finger has a hit test of its own` (cc63119589) is for: the end of a pan finds the node it began on, the scroll
# gesture ends, and the next pan, the swipe back, starts as a new one. The pull of the tab panel hears its end and does not stay pulled.
#   AzCalendar   its phone scenario and the QA's swipe checks of the e2e session (an adb swipe up scrolls the page, an adb swipe down scrolls it back)
#   AzWidgets    the touch scenarios of the tab strip (tab_touch_phone.json) and the band scenario (tab_ribbon_band.json), then the `tabs` session:
#                the strip on the phone, portrait and landscape, with the pull and the flick of the tab panel
#   scripts/remote.sh run <full sha> ubuntu-22.04 'bash scripts/ci/android_touch_proof_job.sh' --codegen --artifacts 'demo-out/qa-touch/**
#   demo-out/results/*
#   !demo-out/qa-touch/**/*.mp4'
# AZ_TOUCH_STEPS="calendar widgets tabs workspace" picks the steps (default: the first three; `workspace` starts AzWorkspace, the phone build of 9 Dec). The result is in demo-out/qa-touch/<step>/ (the e2e session writes
# e2e/e2e.md and its checks, the tabs session its frames and recordings). A failing check is a RESULT of the job, not a failure of it.
set -uxo pipefail
target=x86_64-linux-android
col=android-x86_64
lib=mobile-e2e
steps=" ${AZ_TOUCH_STEPS:-calendar widgets tabs} "
want() { case "$steps" in *" $1 "*) return 0 ;; *) return 1 ;; esac; }
if [ "${GITHUB_ACTIONS:-}" = "true" ]; then
  sudo rm -rf /usr/share/dotnet /opt/ghc /usr/local/.ghcup /opt/hostedtoolcache/CodeQL 2>/dev/null || true
  python3 -c 'import tomllib' 2>/dev/null || python3 -m pip install --quiet --user tomli==2.2.1 || exit 1
fi
export ANDROID_HOME="${ANDROID_HOME:-/usr/local/lib/android/sdk}"
SDKM="$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager"
yes | "$SDKM" --licenses >/dev/null 2>&1 || true
. "$(dirname "${BASH_SOURCE[0]}")/sdk_install.sh"
az_sdk_install "$SDKM" "ndk;27.0.12077973" "build-tools;34.0.0" "platforms;android-34" || { echo "SDK INSTALL FAILED"; exit 3; }
export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/27.0.12077973"
export JAVA_HOME="${JAVA_HOME_17_X64:-${JAVA_HOME:-}}"
rustup target add "$target"
mkdir -p demo-out/libs demo-out/apps demo-out/results demo-out/qa-touch
python3 scripts/demo_apps.py plan --e2e | tee demo-out/plan.txt
features="$(python3 scripts/demo_apps.py features "$col" "$lib")"
echo "FEATURES $lib: $features"
start=$(date +%s)
bash scripts/demo_lib.sh android "$target" "$features" "demo-out/libs/demolib-$col-$lib" || { echo "LIB $lib FAILED"; exit 3; }
echo "LIB $lib SECONDS: $(( $(date +%s) - start ))"
python3 scripts/demo_build.py android --target "$target" --apps "AzWidgets AzCalendar AzWorkspace" --libs demo-out/libs --out demo-out/apps --results demo-out/results --variant "$lib" \
  || echo "demo_build.py returned non-zero"
ls -la demo-out/apps
widgets_apk="demo-out/apps/AzWidgets-e2e-$col.apk"
calendar_apk="demo-out/apps/AzCalendar-e2e-$col.apk"
workspace_apk="demo-out/apps/AzWorkspace-e2e-$col.apk"

# the Pixel 8: its device profile when the runner has it (else the Pixel 6 of the same screen) and its camera cutout
export AZ_ANDROID_DEVICE=pixel_8
export AZ_ANDROID_OVERLAYS="com.android.internal.emulation.pixel_8 com.android.systemui.emulation.pixel_8"
# every scenario file after the first gets a FRESH process of the app
export AZ_QA_FRESH_APP=1

if want calendar; then
  if [ -e "$calendar_apk" ]; then
    AZ_QA_SCENARIOS="apps/calendar/e2e/calendar_phone.json" timeout 2400 \
      bash scripts/ci/android_qa.sh demo-out/qa-touch/calendar "$calendar_apk" swiftshader_indirect "AzCalendar touch" e2e
    echo "SESSION calendar: exit $?"
  else
    echo "no e2e APK of AzCalendar"
  fi
fi
if want widgets; then
  if [ -e "$widgets_apk" ]; then
    AZ_QA_SCENARIOS="apps/widgets/e2e/tab_touch_phone.json apps/widgets/e2e/tab_ribbon_band.json" timeout 2400 \
      bash scripts/ci/android_qa.sh demo-out/qa-touch/widgets "$widgets_apk" swiftshader_indirect "AzWidgets touch" e2e
    echo "SESSION widgets: exit $?"
  else
    echo "no e2e APK of AzWidgets"
  fi
fi
if want tabs; then
  if [ -e "$widgets_apk" ]; then
    # the landscape pass needs an app of ours in front first: with the launcher in front the display stays portrait (android_qa.sh, "THE KEEPER").
    # Run 48023826638: "the display did not turn to landscape within 45 s" for every scenario file. AzCalendar is the keeper here.
    [ -e "$calendar_apk" ] && export AZ_QA_KEEPER_APK="$calendar_apk"
    timeout 4500 bash scripts/ci/android_qa.sh demo-out/qa-touch/tabs "$widgets_apk" swiftshader_indirect "AzWidgets tabs" tabs
    echo "SESSION tabs: exit $?"
  fi
fi
if want workspace; then
  # AzWorkspace on a phone (it had a phone build and no start: audit 2026-12-10). The e2e session starts it, takes its pictures and runs
  # the generic steps (the touch swipes among them), so a layout that does not fit the phone or a start that dies shows here.
  if [ -e "$workspace_apk" ]; then
    timeout 2400 bash scripts/ci/android_qa.sh demo-out/qa-touch/workspace "$workspace_apk" swiftshader_indirect "AzWorkspace start" e2e
    echo "SESSION workspace: exit $?"
  else
    echo "no e2e APK of AzWorkspace"
  fi
fi
echo "JOB SECONDS: $(( $(date +%s) - start ))"
exit 0
