#!/usr/bin/env bash
# sidebar_fidelity_gate.sh: the gates a change of the sidebar family's widgets (layout/src/widgets) can break, on ONE runner, every step with
# its real exit code: the tests of azul-layout as the workspace job of rust.yml runs them, and the two clippy invocations of the clippy job.
#
#   scripts/remote.sh run <full sha> ubuntu-22.04 'bash scripts/ci/sidebar_fidelity_gate.sh' --codegen --artifacts 'gate-out/**'
#
# SF_GATE_ONLY names the steps (none named = all of them):
#   tests, clippy, clippy_features   azul-layout as the CI runs it
#   dll       the source contracts of the shells and the unit tests of the window controls (dll/src/desktop/csd.rs)
#   appkit    the tests of azul-appkit with its `azul` feature and of AzWidgets, over the real libazul (docapps_gate.sh lib, tests)
#   android   the Android shell type-checks for a phone (scripts/ci/android_check.sh)
#   autofix   api.json agrees with the source: the commands of the CI's autofix job, then no change in the tree
set -uo pipefail
mkdir -p gate-out
if command -v apt-get >/dev/null 2>&1; then
  { sudo apt-get update -qq && sudo apt-get install -y -qq fonts-liberation fonts-dejavu-core; } >/dev/null 2>&1 || echo "the fonts could not be installed"
fi
FEATURES="azul-core/serde-json,azul-core/url,azul-layout/json,azul-layout/e2e-server,azul-layout/updater"
only="${SF_GATE_ONLY:-}"
names=()
codes=()
run() {
  local name="$1"
  shift
  case ",$only," in
    ",,") ;;
    *",$name,"*) ;;
    *) return 0 ;;
  esac
  echo "=== STEP $name"
  "$@"
  local code=$?
  names+=("$name")
  codes+=("$code")
  echo "=== STEP $name: exit $code"
}

tests() {
  export AZ_REQUIRE_TEST_FONTS=1
  cargo test -p azul-layout --lib --tests --features "$FEATURES" --no-fail-fast -- --skip run_all_e2e_scenarios 2>&1 | tee gate-out/layout-tests.txt
  local code="${PIPESTATUS[0]}"
  ./scripts/zero_test_guard.sh gate-out/layout-tests.txt || code=1
  grep -E "^test .* FAILED|^---- |test result:" gate-out/layout-tests.txt | head -80
  return "$code"
}
run tests tests

clippy() {
  cargo clippy -p azul-layout --all-targets -- -D warnings 2>&1 | tee gate-out/clippy.txt
  return "${PIPESTATUS[0]}"
}
run clippy clippy

clippy_features() {
  cargo clippy -p azul-layout --all-targets --features "$FEATURES,azul-layout/e2e-json" -- -D warnings 2>&1 | tee gate-out/clippy-features.txt
  return "${PIPESTATUS[0]}"
}
run clippy_features clippy_features

# the runner's disk is 14 GB: what the steps before built is not needed by the heavy ones after (the generated bindings in
# target/codegen stay)
reclaim() {
  df -h / | tail -1
  cargo clean --profile dev >/dev/null 2>&1 || true
  cargo clean --profile test >/dev/null 2>&1 || true
  df -h / | tail -1
}

dll() {
  local code=0
  reclaim
  bash scripts/ci/dll_contracts.sh 2>&1 | tee gate-out/dll-contracts.txt
  [ "${PIPESTATUS[0]}" -eq 0 ] || code=1
  cargo test -p azul-dll --lib --no-fail-fast csd 2>&1 | tee gate-out/dll-csd.txt
  [ "${PIPESTATUS[0]}" -eq 0 ] || code=1
  return "$code"
}
run dll dll

appkit() {
  reclaim
  DOCAPPS_ONLY=lib,tests DOCAPPS_APPS=AzWidgets bash scripts/ci/docapps_gate.sh 2>&1 | tee gate-out/appkit.txt
  return "${PIPESTATUS[0]}"
}
run appkit appkit

android() {
  reclaim
  bash scripts/ci/android_check.sh 2>&1 | tee gate-out/android.txt
  return "${PIPESTATUS[0]}"
}
run android android

autofix() {
  local code=0
  cargo run -r -p azul-doc -- autofix 2>&1 | tail -20
  cargo run -r -p azul-doc -- autofix explain 2>&1 | tail -5
  cargo run -r -p azul-doc -- patch safe target/autofix/patches || code=1
  cargo run -r -p azul-doc -- patch target/autofix/patches || code=1
  cargo run -r -p azul-doc -- normalize || code=1
  git diff --stat | tee gate-out/autofix-diff.txt
  if ! git diff --quiet; then
    git diff api.json | head -300 | tee -a gate-out/autofix-diff.txt
    code=1
  fi
  return "$code"
}
run autofix autofix

bad=0
for i in "${!names[@]}"; do
  echo "STEP ${names[$i]} ${codes[$i]}"
  [ "${codes[$i]}" -eq 0 ] || bad=1
done
exit "$bad"
