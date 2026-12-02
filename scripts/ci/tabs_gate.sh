#!/usr/bin/env bash
# tabs_gate.sh: the gate of the cutout / system bar / tab strip work on one Ubuntu runner, every step with its REAL exit code.
#
#   scripts/remote.sh run <full sha or ci-wip ref> ubuntu-22.04 'TABS_ONLY=<step>,<step> bash scripts/ci/tabs_gate.sh' [--codegen] \
#     --artifacts 'api.json
# api.diff'
#
# Steps (TABS_ONLY names them; none named = all of them):
#   tests      the tests of the work by name, in azul-core and azul-layout, with the CI's feature list
#   workspace  the CI's workspace test command of css, core, layout and webrender in full (the gate before a push)
#   clippy     the CI's clippy line of the three crates, the test targets included
#   autofix    api.json through azul-doc: `autofix add` for the new functions, patches until there are none, normalize; the
#              result is api.json (upload it) and api.diff (what it changed); then a SECOND round that must change nothing
#   doc_check  azul-doc check (the double-drop invariant, the guide links) and azul-doc check layout
#   widgets_check  the AzWidgets example builds over the C ABI (the QA build, scripts/ci/desktop_e2e_build.sh; after the autofix step's api.json)
#   dll_check  codegen of the bindings from the api.json as it stands, cargo check of azul-dll, the srcgate tests (no --codegen needed)
#   dll_tests  the bindings, then `cd dll && cargo test` as the CI's "DLL tests" step (the flora window's mask test is one of them)
# A step that fails does not stop the ones after it; the last lines are one `STEP <name> <exit>` each, and the exit code of the
# script is 0 only when every step that ran passed.
set -uo pipefail
names=()
codes=()
only="${TABS_ONLY:-}"

run() {
  local name="$1"
  shift
  case ",$only," in
    ",,") ;;
    *",$name,"*) ;;
    *) return 0 ;;
  esac
  echo "=== STEP $name: $* ==="
  "$@"
  local code=$?
  names+=("$name")
  codes+=("$code")
  echo "=== STEP $name: exit $code ==="
}

features="azul-core/serde-json,azul-core/url,azul-layout/json,azul-layout/e2e-server,azul-layout/updater"

tests() {
  local code=0
  # the tests of this work by name: the module names carry them
  cargo test -p azul-css -p azul-core -p azul-layout --lib --features "$features" --no-fail-fast -- \
    display_features display_ops tab_strip tab_pills tab_flip ribbon_touch 2>&1 | tee tabs-tests.txt
  code=${PIPESTATUS[0]}
  return "$code"
}
run tests tests

workspace() {
  sudo apt-get update -qq || true
  sudo apt-get install -y fonts-liberation fonts-dejavu-core || true
  AZ_REQUIRE_TEST_FONTS=1 cargo test -p azul-css -p azul-core -p azul-layout -p webrender --lib --tests \
    --features "$features" --no-fail-fast 2>&1 | tee workspace-tests.txt
  local code=${PIPESTATUS[0]}
  ./scripts/zero_test_guard.sh workspace-tests.txt || code=1
  return "$code"
}
run workspace workspace

clippy() {
  # CLIPPY_ALLOW: lints (comma separated, without the clippy:: prefix) that do not fail the step - except on a line this
  # branch changed - while the rest of the tree is not clean (the doc lints of the 2026-12-01 docs rewrite:
  # doc_markdown,too_long_first_doc_paragraph,missing_safety_doc). `-A clippy::doc_markdown` on the command line does
  # nothing here: the crates set `#![warn(clippy::pedantic)]` in their lib.rs and a level in the source outranks the
  # command line; scripts/ci/clippy_filtered.py caps the lints to warnings and sorts them.
  if [ -n "${CLIPPY_ALLOW:-}" ]; then
    local base=()
    if git fetch -q --depth=1 origin master && git rev-parse -q --verify FETCH_HEAD >/dev/null; then
      base=(--base FETCH_HEAD)
    else
      echo "clippy: could not fetch origin master: the allowed lints are not checked on the changed lines"
    fi
    python3 scripts/ci/clippy_filtered.py --allow "$CLIPPY_ALLOW" "${base[@]}" -- \
      -p azul-core -p azul-css -p azul-layout --all-targets --features "$features" 2>&1 | tee clippy.txt
    return "${PIPESTATUS[0]}"
  fi
  cargo clippy -p azul-core -p azul-css -p azul-layout --all-targets --features "$features" -- -D warnings 2>&1 | tee clippy.txt
  return "${PIPESTATUS[0]}"
}
run clippy clippy

# api.json: `autofix add` stages the functions (a plain `autofix` syncs TYPES only), the patches are applied until the scan finds
# none, and the tree is normalized. The functions are the ones the work added to the API.
api_functions=(
  CallbackInfo.get_display_features
  LayoutCallbackInfo.get_display_features
  StatusBarBand.from_display
  TabHeader.set_status_bar
  TabHeader.with_status_bar
  TabHeader.set_flip
  TabHeader.with_flip
  TabContent.set_flip_of
  TabContent.with_flip_of
  Ribbon.set_status_bar
  Ribbon.with_status_bar
  Ribbon.set_flip
  Ribbon.with_flip
  TabHeader.set_content_toggle
  TabHeader.with_content_toggle
  TabContent.set_content_toggle
  TabContent.with_content_toggle
  TabContent.set_content_inset
  TabContent.with_content_inset
  Ribbon.set_content_toggle
  Ribbon.with_content_toggle
  Ribbon.set_content_inset
  Ribbon.with_content_inset
)
autofix_round() {
  # a critical FFI error does not stop the round: the patches were written anyway ("fix the errors before proceeding with
  # codegen"), so they are applied, the error is printed in full and the exit code of the LAST round carries it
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
  # round 2 on the result: nothing may change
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

doc_check() {
  local code=0
  # the examples lint reads target/codegen: the bindings of THIS api.json, not the cache's older ones
  cargo run -r -p azul-doc -- codegen all || return 1
  cargo run -r -p azul-doc -- check || code=1
  cargo run -r -p azul-doc -- check layout || code=1
  return "$code"
}
run doc_check doc_check

dll_check() {
  local code=0
  # the bindings of the api.json as it stands NOW (after the autofix step): azul-dll does not build without them, and a struct
  # that grew (WindowFlags) must be the same size on both sides
  cargo run -r -p azul-doc -- codegen all || return 1
  cargo check -p azul-dll || code=1
  cargo test -p azul-srcgate --no-fail-fast || code=1
  return "$code"
}
run dll_check dll_check

# The unit and integration tests of azul-dll in its default features, as the CI's "DLL tests" step runs them (the bindings of the
# api.json as it stands first: azul-dll does not build without them). The tests of the flora window's masks, the shells' pure
# logic (android_core, ios_logic) and the compositor live here, not in the three crates the `workspace` step tests.
dll_tests() {
  cargo run -r -p azul-doc -- codegen all || return 1
  (cd dll && cargo test --no-fail-fast 2>&1 | tee ../dll-tests.txt)
  local code=${PIPESTATUS[0]}
  ./scripts/zero_test_guard.sh dll-tests.txt || code=1
  return "$code"
}
run dll_tests dll_tests

# AzWidgets over the C ABI: the page of this work builds against the bindings of the api.json as it stands. Not
# `cargo check -p AzWidgets`: azul-dll refuses the `link-dynamic` feature the example asks for without the shipped library, which
# is what the QA build makes (the same build the pictures job runs).
widgets_check() {
  cargo run -r -p azul-doc -- codegen all || return 1
  bash scripts/ci/desktop_e2e_build.sh linux AzWidgets
}
run widgets_check widgets_check

echo
bad=0
if [ "${#names[@]}" -eq 0 ]; then
  echo "no step ran: TABS_ONLY=$only names none"
  exit 1
fi
for i in "${!names[@]}"; do
  echo "STEP ${names[$i]} ${codes[$i]}"
  [ "${codes[$i]}" -eq 0 ] || bad=1
done
exit "$bad"
