#!/usr/bin/env bash
# l10n_start_job.sh: ONE runner job for the words said at the START of an app (E123): `register` hands the thread the system's language
# (the app config's `system_style`) unless the app chose one, so `start()` code says German on a German desktop.
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/ci/l10n_start_job.sh' --codegen --artifacts $'l10n-out/**'
# L10N_ONLY names the steps (comma separated; none named = all). Every step has its REAL exit code; the last lines are one `STEP <name> <exit>` each.
set -uo pipefail
names=()
codes=()
only="${L10N_ONLY:-}"
OUT="$PWD/l10n-out"
LINK="$PWD/l10n-link"
mkdir -p "$OUT" "$LINK"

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

lib() {
  cargo build -p azul-dll --features build-dll,test-hooks 2>&1 | tail -5
  local code="${PIPESTATUS[0]}"
  cp target/debug/libazul.so "$LINK/" || return 1
  nm -D "$LINK/libazul.so" | grep -q " T AzU8Vec_delete" && echo CABI_OK
  return "$code"
}
run lib lib

# the engine: the C API's AppConfig::create carries the language of the system
dll_env() {
  cargo test -p azul-dll --features build-dll,test-hooks --lib --no-fail-fast the_config_of_the_c_api 2>&1 | tee "$OUT/dll-env.txt" | grep -a '^test \|test result\|^error' | cut -c1-200
  return "${PIPESTATUS[0]}"
}
run dll_env dll_env

export AZ_LINK_PATH="$LINK"
export LD_LIBRARY_PATH="$LINK${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"

appkit_tests() {
  cargo test -p azul-appkit --features azul --lib --no-fail-fast 2>&1 | tee "$OUT/appkit-tests.txt"
  return "${PIPESTATUS[0]}"
}
run appkit_tests appkit_tests

# the start sites: the blank deck, the first workbook, the untitled image and the photo's layer, AzMeet's first words
app_tests() {
  local status=0 pkg
  for pkg in AzShow AzSheets AzPhoto AzMeet; do
    echo "=== app $pkg"
    cargo test -p "$pkg" --lib --no-fail-fast l10n 2>&1 | tee "$OUT/$pkg-tests.txt" | grep -a '^test \|test result\|^error' | cut -c1-200
    [ "${PIPESTATUS[0]}" = 0 ] || status=1
  done
  return "$status"
}
run app_tests app_tests

# the first start of AzTasks through the engine's own executor, in English and in German (E122 still holds)
scenario() {
  local status=0 lang word data code line
  cargo build -p AzTasks 2>&1 | tail -3
  [ -x target/debug/AzTasks ] || { echo "no AzTasks binary"; return 1; }
  local file="$PWD/examples/azul-tasks/e2e/tasks_first_start_says_no_raw_key.json"
  for pair in en:Tasks de:Aufgaben; do
    lang="${pair%%:*}"
    word="${pair##*:}"
    data="$(mktemp -d)"
    mkdir -p "$OUT/shots-$lang"
    AZ_E2E="$file" AZ_E2E_SHOT_DIR="$OUT/shots-$lang" AZ_BACKEND=headless AZ_LOG=off AZLIN_CONFIG=off AZLIN_DATA="$data" \
      timeout 300 target/debug/AzTasks --data "$data" --size 1280x800 --mode light --language "$lang" > "$OUT/aztasks-$lang.txt" 2>&1
    code=$?
    echo "=== scenario $lang exit $code"
    grep -E "^test |^---- |test result|step [0-9]+: " "$OUT/aztasks-$lang.txt" | head -30
    [ "$code" = 0 ] || status=1
    line="$(grep -a '^AZTASKS_LIST ' "$OUT/aztasks-$lang.txt" | head -1)"
    echo "LIST $lang: $line"
    case "$line" in
      *" $word") ;;
      *) echo "WRONG: the first list in $lang is not named '$word'"; status=1 ;;
    esac
    if grep -a '\[l10n\]' "$OUT/aztasks-$lang.txt"; then echo "WRONG: a [l10n] line"; status=1; fi
  done
  return "$status"
}
run scenario scenario

# the real start of AzPhoto on a desktop whose language is German (LANG), with nothing to open: it prints `AZPHOTO_DOC <w>x<h> <layers> <name>` for the
# document it starts with. German desktop: "Unbenannt". English desktop: "Untitled". German desktop with `--language en`: "Untitled" (the choice wins).
photo_start() {
  local status=0 case_ lang flags word data code line
  cargo build -p AzPhoto 2>&1 | tail -3
  [ -x target/debug/AzPhoto ] || { echo "no AzPhoto binary"; return 1; }
  echo '[{"name":"photo_start_waits","only_on":["linux"],"steps":[{"op":"wait_frame"},{"op":"wait_frame"},{"op":"wait_settled","timeout_ms":3000}]}]' > "$OUT/wait.json"
  for case_ in "de:de_DE.UTF-8::Unbenannt" "en:en_US.UTF-8::Untitled" "de-choose-en:de_DE.UTF-8:--language en:Untitled"; do
    lang="${case_%%:*}"
    rest="${case_#*:}"
    loc="${rest%%:*}"
    rest="${rest#*:}"
    flags="${rest%%:*}"
    word="${rest#*:}"
    data="$(mktemp -d)"
    # shellcheck disable=SC2086
    LANG="$loc" LC_ALL="" LANGUAGE="" AZ_E2E="$OUT/wait.json" AZ_BACKEND=headless AZ_LOG=off AZLIN_CONFIG=off AZLIN_DATA="$data" \
      timeout 300 target/debug/AzPhoto --size 1280x800 --mode light $flags > "$OUT/azphoto-$lang.txt" 2>&1
    code=$?
    echo "=== photo $lang exit $code"
    [ "$code" = 0 ] || status=1
    line="$(grep -a '^AZPHOTO_DOC ' "$OUT/azphoto-$lang.txt" | head -1)"
    echo "PHOTO $lang: $line"
    case "$line" in
      *" $word") ;;
      *) echo "WRONG: the document of the start on '$lang' is not named '$word'"; status=1 ;;
    esac
  done
  return "$status"
}
run photo_start photo_start

# strict mode (a `t()` with no words panics in a debug build and a test): the unit tests of every app that says words through the kit
all_apps() {
  L10N_LIB_READY=1 bash scripts/ci/l10n_strict_job.sh 2>&1 | tee "$OUT/all-apps.txt"
  return "${PIPESTATUS[0]}"
}
run all_apps all_apps

echo
bad=0
for i in "${!names[@]}"; do
  echo "STEP ${names[$i]} ${codes[$i]}"
  [ "${codes[$i]}" -eq 0 ] || bad=1
done
exit "$bad"
