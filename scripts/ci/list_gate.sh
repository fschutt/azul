#!/usr/bin/env bash
# list_gate.sh: the gate of the summary list (summary_list.rs, its slot map, its header option and its unread dot) on one
# Ubuntu runner, every step with its REAL exit code. One dispatch per SHA:
#
#   scripts/remote.sh run <full sha> ubuntu-22.04 'bash scripts/ci/list_gate.sh' --codegen --artifacts $'api.json\napi.diff'
#
# Steps (LIST_ONLY names them, comma separated; none named = all of them):
#   tests      the tests of the list and of the widgets by name, in azul-layout, with the CI's feature list
#   manifest   the widget lint manifest (a widget module is in every_widget_dom() or exempted)
#   clippy     the CI's strict clippy line of azul-layout, the test targets included (-D warnings)
#   autofix    api.json through azul-doc: `autofix add` for the new functions, patches until there are none, normalize; the result is
#              api.json (upload it) and api.diff; then a SECOND round that must change nothing
#   doc_check  azul-doc check (the double-drop invariant, the guide links) and azul-doc check layout
#   dll_check  codegen of the bindings from the api.json as it stands, cargo check of azul-dll, the srcgate tests
# A step that fails does not stop the ones after it; the last lines are one `STEP <name> <exit>` each, and the exit code of the script is 0
# only when every step that ran passed.
set -uo pipefail
names=()
codes=()
only="${LIST_ONLY:-}"

run() {
  local name="$1"
  shift
  case ",$only," in
    ",,") ;;
    *",$name,"*) ;;
    *) return 0 ;;
  esac
  echo "=== STEP $name: $*"
  "$@"
  local code=$?
  names+=("$name")
  codes+=("$code")
  echo "=== STEP $name: exit $code"
}

features="azul-core/serde-json,azul-core/url,azul-layout/json,azul-layout/e2e-server,azul-layout/updater"

tests() {
  AZ_REQUIRE_TEST_FONTS=1 cargo test -p azul-layout --lib --features "$features" --no-fail-fast -- \
    summary_list list_view widgets:: dom_lint 2>&1 | tee list-tests.txt
  local code="${PIPESTATUS[0]}"
  # the new tests ran (a filter that matches nothing passes): the slot map's, the fixed heights', the header's and the dot's
  grep -c "summary_list_slots_test::" list-tests.txt
  grep -c "summary_list_fixed_test::" list-tests.txt
  grep -c "summary_list_header_test::" list-tests.txt
  grep -c "summary_list_dot_test::" list-tests.txt
  return "$code"
}
run tests tests

manifest() {
  AZ_REQUIRE_TEST_FONTS=1 cargo test -p azul-layout --features "$features" --no-fail-fast --test all -- widget_lint_manifest 2>&1 | tee list-manifest.txt
  return "${PIPESTATUS[0]}"
}
run manifest manifest

clippy() {
  cargo clippy -p azul-layout --all-targets --features "$features" -- -D warnings 2>&1 | tee list-clippy.txt
  return "${PIPESTATUS[0]}"
}
run clippy clippy

# api.json: `autofix add` stages the functions (a plain `autofix` syncs TYPES only), the patches are applied until the scan finds none,
# and the tree is normalized. The functions are the ones the change added to the API.
api_functions=(
  SummaryList.set_unread_dot
  SummaryList.with_unread_dot
  SummaryRow.with_accessible_name
  SummaryRow.with_tooltip
)

autofix_round() {
  local out code=0
  out=$(cargo run -r -p azul-doc -- autofix 2>&1) || code=$?
  echo "$out" | grep -E "Types to add|Type modifications|Path fixes|Generated|^  [+~] " | head -40
  if [ "$code" -ne 0 ]; then
    echo "$out" | grep -A 40 "critical FFI safety errors" | head -80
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

doc_check() {
  local code=0
  cargo run -r -p azul-doc -- codegen all || return 1
  cargo run -r -p azul-doc -- check || code=1
  cargo run -r -p azul-doc -- check layout || code=1
  return "$code"
}
run doc_check doc_check

dll_check() {
  local code=0
  cargo run -r -p azul-doc -- codegen all || return 1
  cargo check -p azul-dll || code=1
  cargo test -p azlin-srcgate --no-fail-fast || code=1
  return "$code"
}
run dll_check dll_check

echo
bad=0
if [ "${#names[@]}" -eq 0 ]; then
  echo "no step ran: LIST_ONLY=$only names none"
  exit 1
fi
for i in "${!names[@]}"; do
  echo "STEP ${names[$i]} ${codes[$i]}"
  [ "${codes[$i]}" -eq 0 ] || bad=1
done
exit "$bad"
