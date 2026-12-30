#!/usr/bin/env bash
# e2e_job.sh <android|ios> <App> "<scenario file> [<scenario file> ...]": ONE runner job: the QA variant of <App> (the `mobile-e2e` phone library and the app against it, built from the tree the job runs in:
# a SHA or a branch) and the e2e SESSION on it: the app is started with its debug server on and each scenario file's tests run THROUGH THE SERVER (`run_e2e_tests`), whose answer keeps the RESPONSE of every step
# (get_animations, get_display_list, get_node_css_properties, ...): demo-out/qa-e2e/**/logs/scenario-<file stem>.json, the pictures of its take_screenshot steps as scenario-<stem>-shot-NNN.png, and the log.
# AZ_QA_EXTRA_ENV="KEY=VALUE;KEY=VALUE" hands more knobs to the app (TABS: AZ_DEV=reconcile-debug prints the [reconcile] lines: Android reconcile-<stem>.txt, iOS console-N.err.txt).
#   scripts/remote.sh run <full sha> ubuntu-22.04 'AZ_QA_EXTRA_ENV=AZ_DEV=reconcile-debug bash scripts/ci/e2e_job.sh android AzWidgets apps/widgets/e2e/tab_label_frames.json' --codegen --artifacts 'demo-out/qa-e2e/**
#   !demo-out/qa-e2e/**/*.mp4'
#   scripts/remote.sh run <full sha> macos-15 'AZ_QA_EXTRA_ENV=AZ_DEV=reconcile-debug bash scripts/ci/e2e_job.sh ios AzWidgets apps/widgets/e2e/tab_label_frames.json' --codegen --artifacts '...'
set -uxo pipefail
# every scenario file after the first gets a FRESH process of the app (AZ_QA_FRESH_APP=0 turns it off): files that share one page see what the file before left behind
export AZ_QA_FRESH_APP="${AZ_QA_FRESH_APP:-1}"
platform="${1:?android or ios}"; app="${2:?an app name of the manifest, e.g. AzWidgets}"; files="${3:?the scenario file(s), space separated}"
# the session the QA script runs on the booted phone: e2e (the scenario files through the debug server), or another of android_qa.sh / ios_qa.sh (`call`: scripts/azmeet_phone_proof.py)
session="${AZ_QA_SESSION:-e2e}"
# the QA library the app links: `mobile-e2e`, or its iroh twin `mobile-e2e-iroh` for an app whose manifest entry says `e2e_lib = "mobile-e2e-iroh"` (AzMeet, AzCompanion)
lib="${AZ_E2E_LIB:-mobile-e2e}"
mkdir -p demo-out/libs demo-out/apps demo-out/results
python3 scripts/demo_apps.py plan --e2e | tee demo-out/plan.txt
case "$platform" in
  android)
    # AZ_QA_ANDROID_TARGET=aarch64-linux-android builds the QA app of a real phone (arm64) instead of the emulator's; with AZ_QA_SESSION=none nothing is run on it
    target="${AZ_QA_ANDROID_TARGET:-x86_64-linux-android}"
    case "$target" in aarch64-linux-android) col=android-arm64 ;; *) col=android-x86_64 ;; esac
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
    features="$(python3 scripts/demo_apps.py features "$col" "$lib")"
    echo "FEATURES $lib: $features"
    bash scripts/demo_lib.sh android "$target" "$features" "demo-out/libs/demolib-$col-$lib" || { echo "LIB $lib FAILED"; exit 3; }
    python3 scripts/demo_build.py android --target "$target" --apps "$app" --libs demo-out/libs --out demo-out/apps --results demo-out/results --variant "$lib" || echo "demo_build.py returned non-zero"
    ls -la demo-out/apps
    apk="$(ls demo-out/apps/$app-e2e-$col.apk 2>/dev/null | head -n 1)"
    [ -n "$apk" ] || { echo "no e2e APK of $app"; exit 3; }
    [ "$session" = none ] && { echo "SESSION none: $apk built, nothing run"; exit 0; }
    AZ_QA_SCENARIOS="$files" timeout 3000 bash scripts/ci/android_qa.sh demo-out/qa-e2e "$apk" swiftshader_indirect "$app e2e" "$session" ;;
  ios)
    target=aarch64-apple-ios-sim
    rustup target add "$target"
    features="$(python3 scripts/ci/plan_lib_features.py demo-out/plan.txt libs_ios "$lib" ios-sim)" || exit 3
    echo "FEATURES $lib: $features"
    bash scripts/demo_lib.sh ios "$target" "$features" "demo-out/libs/demolib-ios-sim-$lib" || { echo "LIB $lib FAILED"; exit 3; }
    python3 scripts/demo_build.py ios --target "$target" --apps "$app" --libs demo-out/libs --out demo-out/apps --results demo-out/results --variant "$lib" || echo "demo_build.py returned non-zero"
    ls -la demo-out/apps
    zip="$(ls demo-out/apps/$app-e2e-ios-sim*.zip 2>/dev/null | head -n 1)"
    [ -n "$zip" ] || { echo "no e2e Simulator app of $app"; exit 3; }
    AZ_QA_SCENARIOS="$files" bash scripts/ci/ios_qa.sh demo-out/qa-e2e "$zip" "$app e2e" "$session" ;;
  *) echo "usage: e2e_job.sh android|ios <App> \"<files>\""; exit 2 ;;
esac
echo "SESSION e2e $platform: exit $?"
exit 0
