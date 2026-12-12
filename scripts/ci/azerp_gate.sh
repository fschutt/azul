#!/usr/bin/env bash
# azerp_gate.sh: the gate of AzERP (apps/erp) on one Ubuntu runner (or the box), every step with its REAL exit code.
#
#   scripts/remote.sh run <full sha> ubuntu-22.04 'AZERP_GATE=apps,apps_clippy bash scripts/ci/azerp_gate.sh' --codegen \
#     --artifacts '*.txt
# api.json
# api.diff'
#
# Steps (AZERP_GATE names them, comma separated; none named = all of them):
#   srcgate      the repository's source rules alone (cargo test -p azlin-srcgate): no libazul
#   demo_apps    scripts/demo_apps.py check and scripts/test_demo_apps.py (python only)
#   engine_tests the DataTable's tests of this branch (the long press, the text size) in azul-layout, with the CI's feature list
#   engine_clippy the CI's clippy line over azul-core / azul-css / azul-layout (--all-targets, -D warnings), default features and the test set
#   check        codegen, then `cargo check --lib --tests` and clippy -D warnings of the app over the bindings: no libazul is built, so this is the
#                fast loop (the step `apps` below links the app's tests against a built libazul and runs them)
#   apps         the app over the bindings: cargo check --lib --tests and the app's own unit tests; libazul is built once in a
#                folder of its own (the apps link it over the C ABI, as the CI's lib tests do); AZERP_TEST_APPS (space separated) names
#                the apps whose check and unit tests run instead (AzERP AzDashboard AzMonitor: the three that use the DataTable)
#   apps_clippy  clippy -D warnings of the app alone (--no-deps: the path dependencies are not this app's to lint)
#   autofix      api.json through azul-doc (when this branch adds API): `autofix add` of the functions listed in this script, patches
#                until none, normalize, a second round that must change nothing; the result is api.json and api.diff (artifacts to
#                commit). It runs BEFORE check / apps / apps_clippy, which then compile against that api.json.
#   doc_check    azul-doc check
# A step that fails does not stop the ones after it; the last lines are one `STEP <name> <exit>` each, and the exit code of the
# script is 0 only when every step that ran passed.
set -uo pipefail
names=()
codes=()
only="${AZERP_GATE:-}"
apps="${AZERP_APPS:-AzERP}"

compile_failed=0
run() {
  local name="$1"
  shift
  case ",$only," in
    ",,") ;;
    *",$name,"*) ;;
    *) return 0 ;;
  esac
  # the steps that build libazul or lint wait for a tree that compiles: the `check` step says so first
  case "$name" in
    apps | apps_clippy)
      if [ "$compile_failed" -ne 0 ]; then
        echo "=== STEP $name: SKIPPED (the check step found compile errors)"
        names+=("$name")
        codes+=("99")
        return 0
      fi
      ;;
  esac
  echo "=== STEP $name: $*"
  "$@"
  local code=$?
  names+=("$name")
  codes+=("$code")
  echo "=== STEP $name: exit $code"
}

srcgate() {
  cargo test -p azlin-srcgate --no-fail-fast 2>&1 | tee srcgate.txt
  return "${PIPESTATUS[0]}"
}
run srcgate srcgate

demo_apps() {
  local code=0
  python3 scripts/demo_apps.py check || code=1
  python3 scripts/test_demo_apps.py > demo-apps-tests.txt 2>&1 || code=1
  tail -5 demo-apps-tests.txt
  return "$code"
}
run demo_apps demo_apps

# the engine pieces of this branch (layout/src/widgets/data_table.rs): their tests by name, and the CI's strict clippy over the three crates
engine_features="azul-core/serde-json,azul-core/url,azul-layout/json,azul-layout/e2e-server,azul-layout/updater"
engine_tests() {
  sudo apt-get update -qq || true
  sudo apt-get install -y fonts-liberation fonts-dejavu-core || true
  AZ_REQUIRE_TEST_FONTS=1 cargo test -p azul-layout --lib --features "$engine_features" --no-fail-fast -- data_table 2>&1 | tee engine-tests.txt
  local code=${PIPESTATUS[0]}
  ./scripts/zero_test_guard.sh --strict engine-tests.txt || code=1
  return "$code"
}
run engine_tests engine_tests

engine_clippy() {
  local code=0
  cargo clippy -p azul-core -p azul-css -p azul-layout --all-targets -- -D warnings 2>&1 | tee engine-clippy.txt
  [ "${PIPESTATUS[0]}" -eq 0 ] || code=1
  cargo clippy -p azul-core -p azul-css -p azul-layout --all-targets --features "$engine_features" -- -D warnings 2>&1 | tee engine-clippy-features.txt
  [ "${PIPESTATUS[0]}" -eq 0 ] || code=1
  return "$code"
}
run engine_clippy engine_clippy

# api.json: the functions this branch adds to the API are staged with `autofix add` (a plain `autofix` syncs TYPES only), the
# patches are applied until the scan finds none, and the tree is normalized. It runs BEFORE the steps that compile the app: they
# read the bindings of the api.json as it stands then.
api_functions=(
  DataTable.set_text_scale
  DataTable.with_text_scale
)
autofix_round() {
  local out code=0
  out=$(cargo run -r -p azul-doc -- autofix 2>&1) || code=$?
  echo "$out" | grep -E "Types to add|Type modifications|Path fixes|Generated|^  [+~] " | head -40
  if [ "$code" -ne 0 ]; then
    echo "$out" | grep -A 160 "critical FFI safety errors" | head -400
    echo "$out" | tail -8
  fi
  if echo "$out" | grep -q "Generated 0 patches"; then
    return "$code"
  fi
  cargo run -r -p azul-doc -- autofix explain >/dev/null 2>&1
  cargo run -r -p azul-doc -- patch safe target/autofix/patches || return 1
  cargo run -r -p azul-doc -- patch target/autofix/patches || return 1
  return 0
}
autofix() {
  # all the functions in one run; if that fails (one spec the index cannot place), one by one, so the types and the rest still land
  if ! cargo run -r -p azul-doc -- autofix add "${api_functions[@]}"; then
    echo "autofix add of the whole list failed: one function at a time"
    local f
    for f in "${api_functions[@]}"; do
      cargo run -r -p azul-doc -- autofix add "$f" || echo "ADD FAILED: $f"
    done
  fi
  cargo run -r -p azul-doc -- autofix apply || return 1
  local i
  for i in 1 2 3 4 5 6; do
    autofix_round || return 1
  done
  cargo run -r -p azul-doc -- normalize || return 1
  git diff api.json > api.diff
  echo "api.json: $(git diff --stat api.json | tail -1)"
  cp api.json api.round1.json
  autofix_round || return 1
  cargo run -r -p azul-doc -- normalize || return 1
  if ! cmp -s api.json api.round1.json; then
    echo "autofix round 2 changed api.json"
    diff api.round1.json api.json | head -40
    return 1
  fi
  echo "autofix round 2 changed nothing"
  return 0
}
run autofix autofix

check() {
  local code=0 p packages=()
  cargo run -r -p azul-doc -- codegen all || { compile_failed=1; return 1; }
  for p in $apps; do packages+=(-p "$p"); done
  cargo check "${packages[@]}" --lib --tests 2>&1 | tee check.txt
  if [ "${PIPESTATUS[0]}" -ne 0 ]; then
    compile_failed=1
    code=1
  fi
  # lints are a finding, not a stop: the steps after this one still run
  cargo clippy "${packages[@]}" --all-targets --no-deps -- -D warnings 2>&1 | tee check-clippy.txt
  [ "${PIPESTATUS[0]}" -eq 0 ] || code=1
  return "$code"
}
run check check

apps() {
  local code=0 p packages=()
  cargo run -r -p azul-doc -- codegen all || return 1
  # the apps link libazul over the C ABI: its debug build in a folder of its own, as the CI's lib tests have it
  cargo build -p azul-dll --features build-dll || return 1
  local cabi
  cabi="$(mktemp -d)"
  cp target/debug/libazul.so "$cabi/"
  export AZ_LINK_PATH="$cabi"
  # AZERP_TEST_APPS adds the apps whose tests read the DataTable's DOM (AzDashboard, AzMonitor): their unit tests run here, their lints are not this branch's
  local tested="${AZERP_TEST_APPS:-$apps}"
  for p in $tested; do packages+=(-p "$p"); done
  cargo check "${packages[@]}" --lib --tests || code=1
  for p in $tested; do
    cargo test -p "$(python3 scripts/demo_apps.py cargo-package "$p")" --lib --no-fail-fast 2>&1 | tee "$p-tests.txt"
    [ "${PIPESTATUS[0]}" -eq 0 ] || code=1
    ./scripts/zero_test_guard.sh --strict "$p-tests.txt" || code=1
  done
  return "$code"
}
run apps apps

apps_clippy() {
  cargo run -r -p azul-doc -- codegen all || return 1
  local packages=() p
  for p in $apps; do packages+=(-p "$p"); done
  cargo clippy "${packages[@]}" --all-targets --no-deps -- -D warnings 2>&1 | tee apps-clippy.txt
  return "${PIPESTATUS[0]}"
}
run apps_clippy apps_clippy


doc_check() {
  local code=0
  cargo run -r -p azul-doc -- codegen all || return 1
  cargo run -r -p azul-doc -- check || code=1
  return "$code"
}
run doc_check doc_check

echo
bad=0
if [ "${#names[@]}" -eq 0 ]; then
  echo "no step ran: AZERP_GATE=$only names none"
  exit 1
fi
for i in "${!names[@]}"; do
  echo "STEP ${names[$i]} ${codes[$i]}"
  [ "${codes[$i]}" -eq 0 ] || bad=1
done
exit "$bad"
