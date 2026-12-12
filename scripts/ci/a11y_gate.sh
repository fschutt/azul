#!/usr/bin/env bash
# a11y_gate.sh: the gate of the accessibility / display settings work on one Ubuntu runner, every step with its REAL exit code.
#
#   scripts/remote.sh run <full sha> ubuntu-22.04 'A11Y_ONLY=<step>,<step> bash scripts/ci/a11y_gate.sh' [--codegen] \
#     --artifacts 'api.json
# api.diff'
#
# Steps (A11Y_ONLY names them; none named = all of them), the shape of scripts/ci/tabs_gate.sh:
#   tests      the tests of the work by name, in azul-css, azul-core and azul-layout, with the CI's feature list
#   workspace  the CI's workspace test command of css, core, layout, webrender and webrender_build in full (`--lib --tests`: layout/tests/ reads the SOURCE of the
#              example apps, so a change of an example can turn a layout test red: the gate of every change that touches an example or layout runs it)
#   clippy     the CI's clippy lines of the three crates, the test targets included, default features and the test feature set
#   autofix    api.json through azul-doc: `autofix add` for the new functions, patches until there are none, normalize; the
#              result is api.json (upload it) and api.diff (what it changed); then a SECOND round that must change nothing
#   doc_check  azul-doc check (the double-drop invariant, the guide links) and azul-doc check layout
#   no_std     the CI's no_std check: azul-css and azul-core without `std` for aarch64-unknown-none (`f32::round` and `f32::mul_add` are std's, not core's)
#   widgets_check  the AzWidgets example type-checks over the C ABI (after the autofix step's api.json)
#   dll_check  codegen of the bindings from the api.json as it stands, cargo check of azul-dll, the srcgate tests
#   doc_tests  the CI's azul-doc tests (release, `--bins`: the e2e ops' classification, the guide link lint, the module map)
#   dll_contracts  the dll's source-scanning contract tests (dll/tests/ files that use only std) with plain rustc: seconds, no codegen
#   dll_default_tests  the CI's `cd dll && cargo test` (default features), --no-fail-fast: the whole target, every red at once
#   dll_tests  the dll's headless window tests of the work (localization_headless, android_language_contract, touch floor)
#   apps_tests the CI's AzWidgets lib tests (against libazul.so) and azul-appkit's two test runs (source sweeps over every example)
#   srcgate    the srcgate tests alone (the env gate, the speech gate, ...): no bindings needed, a few minutes
# A step that fails does not stop the ones after it; the last lines are one `STEP <name> <exit>` each, and the exit code of the
# script is 0 only when every step that ran passed.
set -uo pipefail
names=()
codes=()
only="${A11Y_ONLY:-}"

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
    accessibility text_scale prop_cache_motion system_style_event system_style_notice reduced_motion_tween presentation preference_watch system_language 2>&1 | tee a11y-tests.txt
  code=${PIPESTATUS[0]}
  return "$code"
}
run tests tests

workspace() {
  sudo apt-get update -qq || true
  sudo apt-get install -y fonts-liberation fonts-dejavu-core || true
  AZ_REQUIRE_TEST_FONTS=1 cargo test -p azul-css -p azul-core -p azul-layout -p webrender -p webrender_build --lib --tests \
    --features "$features" --no-fail-fast 2>&1 | tee workspace-tests.txt
  local code=${PIPESTATUS[0]}
  ./scripts/zero_test_guard.sh workspace-tests.txt || code=1
  return "$code"
}
run workspace workspace

# The CI's `no_std check (azul-css, azul-core)`: both crates without their `std` feature for a bare-metal target. A method of f32 that lives in
# std (`round`, `mul_add`, `floor`, `powi`, ...) is no method of core: `libm` has them, and a `cargo check` of the default features never shows
# the difference (master was red in this job after the accessibility conditions of 508911570d, 2026-12-02). Both checks run: the first
# failure must not hide the second.
no_std() {
  local code=0
  rustup target add aarch64-unknown-none || return 1
  cargo check -p azul-css --no-default-features --target aarch64-unknown-none || code=1
  cargo check -p azul-core --no-default-features --target aarch64-unknown-none || code=1
  return "$code"
}
run no_std no_std

# The CI's two clippy steps over the three crates, STRICT (`-D warnings`, no lint allowed): the default features, and the feature set the tests compile.
# Master is clippy-green again (2026-12-02, WP-CLIPPY): a finding is on a line of this branch.
clippy() {
  local code=0
  cargo clippy -p azul-core -p azul-css -p azul-layout --all-targets -- -D warnings 2>&1 | tee clippy.txt
  [ "${PIPESTATUS[0]}" -eq 0 ] || code=1
  cargo clippy -p azul-core -p azul-css -p azul-layout --all-targets --features "$features" -- -D warnings 2>&1 | tee clippy-features.txt
  [ "${PIPESTATUS[0]}" -eq 0 ] || code=1
  return "$code"
}
run clippy clippy

# api.json: `autofix add` stages the functions (a plain `autofix` syncs TYPES only), the patches are applied until the scan finds
# none, and the tree is normalized. The functions are the ones the work added to the API; the types they and the system style
# carry (AccessibilityPreferences, SettingState, ..., SystemStyle.preferences, WindowEventFilter::SystemStyleChanged) follow.
api_functions=(
  CallbackInfo.get_accessibility_preferences
  CallbackInfo.set_accessibility_override
  CallbackInfo.set_system_language_override
  LayoutCallbackInfo.get_accessibility_preferences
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
  cargo test -p azlin-srcgate --no-fail-fast || code=1
  return "$code"
}
run dll_check dll_check

# the gates of the sources alone: they read the tree, so nothing has to be generated first
srcgate() {
  cargo test -p azlin-srcgate --no-fail-fast 2>&1 | tee srcgate.txt
  return "${PIPESTATUS[0]}"
}
run srcgate srcgate

# the tests of azul-doc: the e2e ops' classification (every `DebugEvent` variant has a row in `gene2e.rs::OP_POLICY`), the guide lints
doc_tests() {
  local code
  # as the CI's "Run azul-doc tests" does: release (the tests generate every binding), the bindings first (the examples lint and the
  # bug-class tests read target/codegen), and the zero-test guard
  cargo run -r -p azul-doc -- codegen all || return 1
  cargo test -r -p azul-doc --bins --no-fail-fast 2>&1 | tee doc-tests.txt
  code=${PIPESTATUS[0]}
  ./scripts/zero_test_guard.sh --strict doc-tests.txt || code=1
  return "$code"
}
run doc_tests doc_tests

# the dll's source-scanning contract tests (the files of dll/tests/ that use only std), compiled one by one with plain rustc: the shells'
# sources and the shared window code are restructured by every work package, and a test that names a method by its text goes red
# in the CI's whole-target run, which a subset of test targets never shows (the funnel split of the system style, 2026-12-02)
run dll_contracts bash scripts/ci/dll_contracts.sh

# the CI's "Run DLL tests": every test of the dll with its default features, every test binary to its end (--no-fail-fast: the first red
# binary must not hide the ones after it)
dll_default_tests() {
  local code
  cargo run -r -p azul-doc -- codegen all || return 1
  (cd dll && cargo test --no-fail-fast 2>&1) | tee dll-default-tests.txt
  code=${PIPESTATUS[0]}
  ./scripts/zero_test_guard.sh dll-default-tests.txt || code=1
  return "$code"
}
run dll_default_tests dll_default_tests

# the headless window tests of the dll that stand for the work: the system's language and preferences adopted by a real
# (headless) window with a real layout callback and Fluent resources, the Android shell's source contracts, the touch floor
# (the shell's adoption of a changed style). Heavy (the dll with its tests): codegen first.
dll_tests() {
  cargo run -r -p azul-doc -- codegen all || return 1
  cargo test -p azul-dll --features build-dll --no-fail-fast \
    --test localization_headless --test android_language_contract --test headless_touch_floor_on_a_phone 2>&1 | tee dll-tests.txt
  return "${PIPESTATUS[0]}"
}
run dll_tests dll_tests

# (BEFORE apps_tests on purpose: apps_tests builds libazul.so into target/debug, and azul-dll's build script refuses to build a link-dynamic
# crate into a directory that holds the real libazul.so - the 2026-12-02 job that ran the two in the other order failed here, with apps_tests green)
# AzWidgets over the C ABI: the page of this work type-checks against the bindings of the api.json as it stands
widgets_check() {
  cargo run -r -p azul-doc -- codegen all || return 1
  cargo check -p azlin-widgets --lib --tests
}
run widgets_check widgets_check

# the CI's tests of the example apps that this work touches: libazul.so (the C ABI the link-dynamic example lib tests run against), then
# `cargo test -p azlin-widgets --lib` against it, and azlin-appkit's two runs (the shipped branch and `test-hooks`): the appkit holds the
# source sweeps over every example (danger_ink_tests: no literal red) that a demo of this work can break
apps_tests() {
  local code=0
  cargo run -r -p azul-doc -- codegen all || return 1
  cargo build -p azul-dll --features build-dll || return 1
  mkdir -p "$PWD/target/azul-cabi" && cp target/debug/libazul.so "$PWD/target/azul-cabi/" || return 1
  AZ_LINK_PATH="$PWD/target/azul-cabi" cargo test -p azlin-widgets --lib --no-fail-fast 2>&1 | tee azul-widgets-tests.txt
  [ "${PIPESTATUS[0]}" -eq 0 ] || code=1
  ./scripts/zero_test_guard.sh --strict azul-widgets-tests.txt || code=1
  cargo test -p azlin-appkit --no-fail-fast 2>&1 | tee azul-appkit-tests.txt
  [ "${PIPESTATUS[0]}" -eq 0 ] || code=1
  ./scripts/zero_test_guard.sh --strict azul-appkit-tests.txt || code=1
  cargo test -p azlin-appkit --features test-hooks --no-fail-fast 2>&1 | tee azul-appkit-test-hooks-tests.txt
  [ "${PIPESTATUS[0]}" -eq 0 ] || code=1
  ./scripts/zero_test_guard.sh --strict azul-appkit-test-hooks-tests.txt || code=1
  return "$code"
}
run apps_tests apps_tests

echo
bad=0
if [ "${#names[@]}" -eq 0 ]; then
  echo "no step ran: A11Y_ONLY=$only names none"
  exit 1
fi
for i in "${!names[@]}"; do
  echo "STEP ${names[$i]} ${codes[$i]}"
  [ "${codes[$i]}" -eq 0 ] || bad=1
done
exit "$bad"
