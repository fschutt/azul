#!/usr/bin/env bash
# sidebar_fidelity_gate.sh: the gates a change of the sidebar family's widgets (layout/src/widgets) can break, on ONE runner, every step with
# its real exit code: the tests of azul-layout as the workspace job of rust.yml runs them, and the two clippy invocations of the clippy job.
#
#   scripts/remote.sh run <full sha> ubuntu-22.04 'bash scripts/ci/sidebar_fidelity_gate.sh' --codegen --artifacts 'gate-out/**'
#
# SF_GATE_ONLY names the steps (tests, clippy, clippy_features; none named = all of them).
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

bad=0
for i in "${!names[@]}"; do
  echo "STEP ${names[$i]} ${codes[$i]}"
  [ "${codes[$i]}" -eq 0 ] || bad=1
done
exit "$bad"
