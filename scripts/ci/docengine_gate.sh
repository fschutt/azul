#!/usr/bin/env bash
# docengine_gate.sh: the gate of the two engine pieces the document apps need: CellGrid's dots (`CellGrid::grid_dots`, an app's grid without
# lines: AzSheets) and the ink and highlight of a rich-text run (`RichFont::color` / `highlight`, `RichTextCommand::SetFontColor` /
# `SetHighlight`: AzWriter's quick access), on one Ubuntu runner, every step with its REAL exit code.
#
#   scripts/remote.sh run <full sha> ubuntu-22.04 'DOCENGINE_ONLY=tests,clippy,autofix bash scripts/ci/docengine_gate.sh' --codegen \
#       --artifacts $'api.diff\ntests.txt'
#
# Steps (DOCENGINE_ONLY names them; none named = all of them):
#   tests      the widgets' tests by name, in azul-layout, with the CI's feature list: the grid, the rich text, the themes' declaration rules, the ribbon
#   clippy     the CI's clippy line of azul-layout, the test targets included
#   autofix    api.json through azul-doc: `autofix add` for the new functions, patches until there are none, normalize; the result is
#              api.json and api.diff (upload the diff, it is small); then a SECOND round that must change nothing
#   doc_check  azul-doc check (the double-drop invariant, the guide links) and azul-doc check layout
#   workspace  the CI's workspace line (azul-css, azul-core, azul-layout, webrender: --lib --tests), the zero-test guard
#   srcgate    the repository's source rules alone (cargo test -p azlin-srcgate)
# A step that fails does not stop the ones after it; the last lines are one `STEP <name> <exit>` each, and the exit code of the script is 0
# only when every step that ran passed.
set -uo pipefail
names=()
codes=()
only="${DOCENGINE_ONLY:-}"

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
    cell_grid rich_text widgets::themes theme_pairs ribbon widgets::dialog 2>&1 | tee tests.txt
  return "${PIPESTATUS[0]}"
}
run tests tests

clippy() {
  cargo clippy -p azul-layout --all-targets --features "$features" -- -D warnings 2>&1 | tee clippy.txt
  return "${PIPESTATUS[0]}"
}
run clippy clippy

# api.json: `autofix add` stages the functions (a plain `autofix` syncs TYPES only: the new fields of RichFont and CellGrid, the new variants of
# RichTextCommand), the patches are applied until the scan finds none, and the tree is normalized.
api_functions=(
  RichFont.with_color
  RichFont.with_highlight
  CellGrid.set_grid_dots
  CellGrid.with_grid_dots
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

# the CI's workspace line EXACTLY (rust.yml, "Run workspace lib + integration tests"): layout/tests reads the source of some example apps, so a
# change to an app is tested here too, and the zero-test guard as the CI runs it
workspace() {
  AZ_REQUIRE_TEST_FONTS=1 cargo test -p azul-css -p azul-core -p azul-layout -p webrender -p webrender_build --lib --tests \
    --features "$features" --no-fail-fast 2>&1 | tee workspace.txt
  local code="${PIPESTATUS[0]}"
  ./scripts/zero_test_guard.sh workspace.txt || code=1
  return "$code"
}
run workspace workspace

# the source rules of the repository (no global state, aggregates as statics, tests in adjacent files, ...) over the tree as it is
srcgate() {
  cargo test -p azlin-srcgate --no-fail-fast 2>&1 | tee srcgate.txt
  return "${PIPESTATUS[0]}"
}
run srcgate srcgate

echo
bad=0
if [ "${#names[@]}" -eq 0 ]; then
  echo "no step ran: DOCENGINE_ONLY=$only names none"
  exit 1
fi
for i in "${!names[@]}"; do
  echo "STEP ${names[$i]} ${codes[$i]}"
  [ "${codes[$i]}" -eq 0 ] || bad=1
done
exit "$bad"
