#!/usr/bin/env bash
# docapps_gate.sh: the gate and the pictures of the three document apps (AzWriter, AzSheets, AzShow) and of what they share (azul-appkit: the
# open documents, the flow editor) on ONE runner, every step with its REAL exit code, libazul built once.
#
#   scripts/remote.sh run <ref> ubuntu-22.04 'DOCAPPS_ONLY=check,tests bash scripts/ci/docapps_gate.sh' --codegen \
#       --artifacts $'docapps-out/**\napi.json'
#
# DOCAPPS_E2E_DIR names the folder of the scenario files in the app's example folder (default e2e; AzCode's audit is in e2e-audit).
# DOCAPPS_APPS names the apps the gate steps use (default: AzWriter AzSheets AzShow; AzCode too); DOCAPPS_STEMS limits the scenario files the
# pictures run (a shell pattern such as code_nav_*); DOCAPPS_ONLY names the steps (none named = all of them):
#   appkit    azul-appkit's plain unit tests (no libazul, no codegen: docs, flow_rules, the localization check)
#   check     the apps over the generated bindings: `cargo check --lib --tests` (a stub libazul: a check links nothing) and azlin-appkit with
#             its `azul` feature (docs_ui, flow)
#   clippy    `cargo clippy --all-targets --no-deps -D warnings` of the apps; azlin-appkit fails only on warnings in the modules the document
#             apps added (the rest of appkit is the lint sweep's after the landings)
#   srcgate   the repository's source rules (cargo test -p azlin-srcgate): no libazul, no codegen
#   demo      scripts/demo_apps.py check + scripts/test_demo_apps.py (the manifest's phone entries)
#   lib       the real libazul with the debug server, the E2E scripting and the test hooks (`build-dll,test-hooks`), kept in docapps-link/
#   tests     the apps' unit tests and azul-appkit's (with its `azul` feature) over that libazul
#   pictures  the AFTER: the apps built over that libazul, every scenario file of examples/azul-{writer,sheets,show}/e2e run through the engine's
#             own executor (AZ_E2E=<file>: the app runs the file and exits), each take_screenshot a PNG in docapps-out/after-<variant>/<file>/;
#             the variants are `sample` (--sample: a data folder with the sample data) and `empty` (a first start with no data)
#   before    the BEFORE: the example folders of DOCAPPS_BEFORE (a full SHA of master) put back, the apps built again, the first-look files only
#             (they assert nothing), docapps-out/before-<variant>/<file>/; it runs right after `lib` (it needs no code of ours: its pictures
#             come even when the new apps do not compile) and puts the commit's own folders back before `tests` and `pictures` run
# A step that fails does not stop the ones after it; the last lines are one `STEP <name> <exit>` each, and the exit code of the script is 0
# only when every step that ran passed (a scenario file that fails is a failed step).
set -uo pipefail
names=()
codes=()
only="${DOCAPPS_ONLY:-}"
apps="${DOCAPPS_APPS:-AzWriter AzSheets AzShow}"
LINK="$PWD/docapps-link"
OUT="$PWD/docapps-out"
mkdir -p "$LINK" "$OUT"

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

packages=()
# the apps are named by their binary (AzSheets); cargo wants the package (azlin-sheets)
for app in $apps; do packages+=(-p "$(python3 scripts/demo_apps.py cargo-package "$app")"); done

# a stub libazul in a folder of its own: azul-dll's build script refuses a libazul that lies in the cargo profile directory, and a check
# links nothing
stub_link() {
  local stub
  stub="$(mktemp -d)"
  : > "$stub/libazul.so"
  echo "$stub"
}

appkit() {
  cargo test -p azlin-appkit --lib --no-fail-fast 2>&1 | tee appkit-tests.txt
  local code="${PIPESTATUS[0]}"
  ./scripts/zero_test_guard.sh --strict appkit-tests.txt || code=1
  return "$code"
}
run appkit appkit

check() {
  local code=0
  AZ_LINK_PATH="$(stub_link)" cargo check "${packages[@]}" --lib --tests > check.txt 2>&1 || code=1
  # the generated code's own warnings come first; what is wrong with the apps follows
  awk '/^error/ {p=1} p' check.txt | head -400
  echo "=== warnings that point into the apps or the kit"
  grep -B2 -A8 -E '^\s+--> examples/azul-(writer|sheets|show|appkit)/' check.txt | head -200
  AZ_LINK_PATH="$(stub_link)" cargo check -p azlin-appkit --features azul --lib --tests > check-appkit.txt 2>&1 || code=1
  awk '/^error/ {p=1} p' check-appkit.txt | head -200
  return "$code"
}
run check check

clippy() {
  local code=0
  export AZ_LINK_PATH
  AZ_LINK_PATH="$(stub_link)"
  # --no-deps: the path dependencies of the apps (azul-storage, azcloud-kit, the dll's build scripts) are not these apps' to lint
  cargo clippy "${packages[@]}" --all-targets --no-deps -- -D warnings 2>&1 | tee apps-clippy.txt
  [ "${PIPESTATUS[0]}" -eq 0 ] || code=1
  # azul-appkit as a whole is the lint sweep's after the app landings: the warnings that point into the modules the document apps
  # added (docs, docs_ui, flow, flow_rules, job, job_ui and their tests) are ours and fail this step
  cargo clippy -p azlin-appkit --features azul --all-targets --no-deps > appkit-clippy.txt 2>&1
  echo "=== clippy warnings of azul-appkit: $(grep -c '^warning' appkit-clippy.txt) in all"
  if grep -B2 -A12 -E '^\s+--> libs/appkit/src/(docs|docs_ui|flow|flow_rules|job|job_ui)(_test)?\.rs' appkit-clippy.txt; then
    echo "clippy: warnings in the document apps' modules of azul-appkit"
    code=1
  fi
  if grep -q '^error' appkit-clippy.txt; then
    grep -A12 '^error' appkit-clippy.txt | head -80
    code=1
  fi
  return "$code"
}
run clippy clippy

srcgate() {
  cargo test -p azlin-srcgate --no-fail-fast 2>&1 | tee srcgate.txt
  return "${PIPESTATUS[0]}"
}
run srcgate srcgate

demo() {
  local code=0
  python3 scripts/demo_apps.py check || code=1
  python3 scripts/test_demo_apps.py || code=1
  return "$code"
}
run demo demo

# ---- the real libazul ----

lib() {
  cargo build -p azul-dll --features build-dll,test-hooks 2>&1 | tail -5
  local code="${PIPESTATUS[0]}"
  cp target/debug/libazul.so "$LINK/" || return 1
  [ "$(nm -D "$LINK/libazul.so" | grep -c " T AzU8Vec_delete")" -gt 0 ] && echo CABI_OK
  return "$code"
}
run lib lib

# ---- the pictures ----

# build_apps <dir>: the apps over the libazul in docapps-link/, their binaries kept in docapps-bin/<dir>/ (a failed app has none)
build_apps() {
  local dir="$1" app
  export AZ_LINK_PATH="$LINK"
  export LD_LIBRARY_PATH="$LINK${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
  mkdir -p "docapps-bin/$dir"
  # an app that does not build must not leave the binary of the build before it to be photographed as this one
  for app in $apps; do rm -f "target/debug/$app"; done
  cargo build --keep-going "${packages[@]}" 2>&1 | grep -E "^(error|warning: unused)|-->|Finished" | head -80
  for app in $apps; do
    [ -x "target/debug/$app" ] && cp "target/debug/$app" "docapps-bin/$dir/$app"
  done
  ls "docapps-bin/$dir"
}

# shoot <label> <bin dir> <app> <folder> <files: "all" or "first-look"> [app switches ...]: the scenario files of examples/<folder>/e2e through the
# engine's executor, the pictures of each in docapps-out/<label>/<file>/, the verdict lines in docapps-out/<label>/<file>.txt
shoot() {
  local label="$1" bindir="$2" app="$3" folder="$4" which="$5"
  shift 5
  local bin="$PWD/docapps-bin/$bindir/$app" file stem data code status=0
  [ -x "$bin" ] || { echo "no binary for $app in $bindir"; return 1; }
  for file in "$folder"/"${DOCAPPS_E2E_DIR:-e2e}"/*.json; do
    [ -e "$file" ] || continue
    stem="$(basename "$file" .json)"
    # DOCAPPS_STEMS: a shell pattern of the scenario files to run (code_nav_*), none named = all of them
    case "$stem" in ${DOCAPPS_STEMS:-*}) ;; *) continue ;; esac
    case "$which" in
      first-look) case "$stem" in *_first_look) ;; *) continue ;; esac ;;
    esac
    data="$(mktemp -d)"
    mkdir -p "$OUT/$label/$stem"
    AZ_E2E="$PWD/$file" AZ_E2E_SHOT_DIR="$OUT/$label/$stem" AZ_BACKEND=headless AZ_LOG=off AZLIN_CONFIG=off \
      timeout 300 "$bin" --data-dir "$data" "$@" > "$OUT/$label/$stem.txt" 2>&1
    code=$?
    echo "=== scenario $label/$stem exit $code ($(find "$OUT/$label/$stem" -name '*.png' | wc -l) pictures)"
    grep -E "^test |^---- |test result|step [0-9]+: " "$OUT/$label/$stem.txt" | head -60
    [ "$code" = 0 ] || status=1
  done
  return "$status"
}

# the app and its folder
folder_of() {
  case "$1" in
    AzWriter) echo apps/writer ;;
    AzSheets) echo apps/sheets ;;
    AzShow) echo apps/show ;;
    AzCode) echo apps/code ;;
  esac
}

before() {
  local status=0 app
  if [ -z "${DOCAPPS_BEFORE:-}" ]; then
    echo "DOCAPPS_BEFORE names no commit"
    return 1
  fi
  # master's example folders put back over the tree (the scenario files, which master has not, stay)
  git fetch --depth=1 origin "$DOCAPPS_BEFORE" || return 1
  git checkout "$DOCAPPS_BEFORE" -- libs/appkit apps/writer apps/sheets apps/show || return 1
  build_apps before || status=1
  for app in $apps; do
    shoot before-sample before "$app" "$(folder_of "$app")" first-look --sample || status=1
    shoot before-empty before "$app" "$(folder_of "$app")" first-look || status=1
  done
  # the folders of the commit this run checked out again: the steps after this one test and shoot the NEW apps
  git checkout HEAD -- libs/appkit apps/writer apps/sheets apps/show || status=1
  return "$status"
}
run before before

tests() {
  local code=0 app
  export AZ_LINK_PATH="$LINK"
  export LD_LIBRARY_PATH="$LINK${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
  # one package at a time: a compile error in one app must not hide the tests of the others
  for app in $apps; do
    cargo test -p "$(python3 scripts/demo_apps.py cargo-package "$app")" --lib --no-fail-fast 2>&1 | tee "tests-$app.txt"
    [ "${PIPESTATUS[0]}" -eq 0 ] || code=1
    ./scripts/zero_test_guard.sh --strict "tests-$app.txt" || code=1
  done
  cargo test -p azlin-appkit --features azul --lib --no-fail-fast 2>&1 | tee tests-appkit-azul.txt
  [ "${PIPESTATUS[0]}" -eq 0 ] || code=1
  return "$code"
}
run tests tests

pictures() {
  local status=0 app
  build_apps after || status=1
  for app in $apps; do
    shoot after-sample after "$app" "$(folder_of "$app")" all --sample || status=1
    shoot after-empty after "$app" "$(folder_of "$app")" first-look || status=1
  done
  return "$status"
}
run pictures pictures


echo
bad=0
if [ "${#names[@]}" -eq 0 ]; then
  echo "no step ran: DOCAPPS_ONLY=$only names none"
  exit 1
fi
for i in "${!names[@]}"; do
  echo "STEP ${names[$i]} ${codes[$i]}"
  [ "${codes[$i]}" -eq 0 ] || bad=1
done
find "$OUT" -name '*.png' | sort | head -150
exit "$bad"
