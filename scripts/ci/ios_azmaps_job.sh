#!/usr/bin/env bash
# ios_azmaps_job.sh: ONE macOS run for ledger row E62b: the plain phone library of the tree it runs in, AzMaps against it, and the map on the iOS Simulator
# (scripts/ci/ios_qa.sh session `azmaps`): does the map show its tiles on the CPU renderer after f4cd213b60 (the shells drain the VirtualView updates before a
# CPU frame)? The Android half was proven by run 47873876768.
#   scripts/remote.sh run <full sha> macos-15 'bash scripts/ci/ios_azmaps_job.sh' --codegen --artifacts 'demo-out/qa-azmaps-ios/**
#   demo-out/results/*'
# AZ_QA_MAPS_STARTS=<n> cold starts (default 3). demo-out/qa-azmaps-ios/azmaps/start<N>/ holds the pictures at 20, 45 and 75 s and the console of the start.
set -uxo pipefail
target=aarch64-apple-ios-sim
rustup target add "$target"
mkdir -p demo-out/libs demo-out/apps demo-out/results
python3 scripts/demo_apps.py plan --e2e > demo-out/plan.txt
features="$(python3 scripts/ci/plan_lib_features.py demo-out/plan.txt libs_ios mobile ios-sim)" || exit 3
echo "FEATURES: $features"
bash scripts/demo_lib.sh ios "$target" "$features" "demo-out/libs/demolib-ios-sim-mobile" || { echo "LIB FAILED"; exit 3; }
python3 scripts/demo_build.py ios --target "$target" --apps AzMaps --libs demo-out/libs --out demo-out/apps --results demo-out/results --variant "" || echo "the app did not build"
zip="$(ls demo-out/apps/AzMaps-ios-sim*.zip 2>/dev/null | grep -v -- '-e2e-' | head -n 1)"
[ -n "$zip" ] || { echo "no AzMaps app"; exit 3; }
bash scripts/ci/ios_qa.sh demo-out/qa-azmaps-ios "$zip" AzMaps azmaps
echo "SESSION azmaps: exit $?"
exit 0
