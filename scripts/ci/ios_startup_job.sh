#!/usr/bin/env bash
# ios_startup_job.sh: ONE macOS run: the plain phone library of the tree it runs in, AzWidgets against it, and the cold starts of that app on the iOS Simulator with the engine's own startup timeline on
# (scripts/ci/ios_qa.sh session `startup`: first_present, the layout passes and who asked for each, the font cache rows), so that a fix that landed after the last AFTER build can be measured on its own.
#   scripts/remote.sh run <full sha> macos-15 'bash scripts/ci/ios_startup_job.sh' --codegen --artifacts 'demo-out/qa-startup/**
#   demo-out/layout-begin.txt'
# AZ_QA_STARTS=<n> cold starts (default 6). demo-out/layout-begin.txt holds the `layout_begin` / `layout_exit` lines of every start (E76: ONE layout before the first picture, no second pass asked by
# applicationDidBecomeActive), demo-out/qa-startup/ the console of every start and startup.md.
set -uxo pipefail
target=aarch64-apple-ios-sim
rustup target add "$target"
mkdir -p demo-out/libs demo-out/apps demo-out/results
python3 scripts/demo_apps.py plan --e2e > demo-out/plan.txt
features="$(python3 scripts/ci/plan_lib_features.py demo-out/plan.txt libs_ios mobile ios-sim)" || exit 3
echo "FEATURES: $features"
bash scripts/demo_lib.sh ios "$target" "$features" "demo-out/libs/demolib-ios-sim-mobile" || { echo "LIB FAILED"; exit 3; }
python3 scripts/demo_build.py ios --target "$target" --apps AzWidgets --libs demo-out/libs --out demo-out/apps --results demo-out/results --variant "" || echo "the app did not build"
zip="$(ls demo-out/apps/AzWidgets-ios-sim*.zip 2>/dev/null | grep -v -- '-e2e-' | head -n 1)"
[ -n "$zip" ] || { echo "no AzWidgets app"; exit 3; }
AZ_QA_STARTS="${AZ_QA_STARTS:-6}" bash scripts/ci/ios_qa.sh demo-out/qa-startup "$zip" AzWidgets startup
echo "SESSION startup: exit $?"
# the passes of every start, one file: the lines the engine's timeline prints for them
: > demo-out/layout-begin.txt
for f in demo-out/qa-startup/*console*.txt demo-out/qa-startup/start-*.txt; do
  [ -f "$f" ] || continue
  echo "== $f" >> demo-out/layout-begin.txt
  grep -E 'layout_begin|layout_exit|layout passes begun|first_present at' "$f" >> demo-out/layout-begin.txt || true
done
cat demo-out/layout-begin.txt
exit 0
