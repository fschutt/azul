#!/usr/bin/env bash
# ios_keyboard_scenario.sh: the soft keyboard over a text field on the iOS Simulator (engine ledger: the keyboard job of WP-S).
#
#   scripts/remote.sh run <full sha> macos-15 'bash scripts/ci/ios_keyboard_scenario.sh' --codegen --artifacts 'demo-out/qa-keyboard/**'
#
# The `mobile-e2e` build of AzWidgets runs the phone scenario examples/azul-widgets/e2e/keyboard_over_the_field.json through its debug server (the session
# of scripts/ci/mobile_e2e.py, the same one QA's matrix uses): the 'Full name' field of the 'Every input type' form is scrolled to the lower edge of the
# screen, a click focuses it, UIKit raises its keyboard (the Simulator's hardware keyboard is disconnected: scripts/ci/ios_qa.sh does that on a runner),
# the shell hears the keyboard's frame (UIKeyboardWillChangeFrameNotification) and the engine glides the page until the field ends above it;
# `assert_above_keyboard` then checks the focused field against the keyboard's top edge the shell reported. The picture of the session after the scenario is
# the Simulator's own screenshot: the keyboard is in it.
#
# Output (demo-out/qa-keyboard/e2e/): qa.md / qa.json (the step `e10-scenario-keyboard_over_the_field` holds the scenario's verdict), shots/ (the Simulator's
# pictures), logs/scenario-keyboard_over_the_field.json (every step's answer, the assertion's message with the two edges in px), the engine's own frames
# (`take_screenshot` of the scenario: before the click, after it).
# Exit 0 when the app ran (the verdict is the report's); 3 when the library did not build; 4 when the app did not.
set -uo pipefail

target=aarch64-apple-ios-sim
mkdir -p demo-out/libs demo-out/apps demo-out/results
rustup target add "$target"
python3 scripts/demo_apps.py plan --e2e > demo-out/plan.txt

features="$(python3 scripts/ci/plan_lib_features.py demo-out/plan.txt libs_ios mobile-e2e ios-sim)" || { echo "no feature plan for mobile-e2e"; exit 3; }
echo "FEATURES mobile-e2e: $features"
start=$(date +%s)
bash scripts/demo_lib.sh ios "$target" "$features" "demo-out/libs/demolib-ios-sim-mobile-e2e" || { echo "LIB mobile-e2e FAILED"; exit 3; }
echo "LIB mobile-e2e SECONDS: $(( $(date +%s) - start ))"

start=$(date +%s)
python3 scripts/demo_build.py ios --target "$target" --apps AzWidgets --libs demo-out/libs --out demo-out/apps --results demo-out/results --variant mobile-e2e \
  || echo "demo_build.py ios returned non-zero"
echo "APP SECONDS: $(( $(date +%s) - start ))"
ls -la demo-out/apps 2>/dev/null
zip="$(ls demo-out/apps/AzWidgets-e2e-ios-sim*.zip 2>/dev/null | head -n 1)"
[ -n "$zip" ] || { echo "no AzWidgets-e2e app (see demo-out/results)"; exit 4; }

AZ_QA_GUI=1 AZ_QA_SCENARIOS="examples/azul-widgets/e2e/keyboard_over_the_field.json" \
  bash scripts/ci/ios_qa.sh demo-out/qa-keyboard "$zip" "AzWidgets keyboard" e2e

echo "=== the verdict of the scenario"
python3 - <<'PY'
import json, pathlib
for f in sorted(pathlib.Path("demo-out/qa-keyboard").glob("**/scenario-keyboard_over_the_field.json")):
    doc = json.loads(f.read_text())
    data = doc.get("data") or {}
    results = data.get("results") or (data.get("value") or {}).get("results") or []
    for r in results:
        print(r.get("name"), "->", r.get("status"))
        for st in r.get("steps") or []:
            if st.get("op", "").startswith("assert") or st.get("status") != "pass":
                print("   ", st.get("op"), st.get("status"), (st.get("error") or json.dumps(st.get("response") or ""))[:300])
PY
exit 0
