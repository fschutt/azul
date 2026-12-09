#!/usr/bin/env bash
# azchat_pictures.sh: the QA of AzChat in one job: the desktop QA build (the shipped library plus the debug server and the e2e
# executor, scripts/ci/desktop_e2e_build.sh), the unit tests of the app linked against that library, and every scenario file of
# examples/azul-chat/e2e (desktop and phone, fake data only: the sample) with its pictures: take_screenshot is a CPU render of the
# window at rest, numbered in capture order from 1, one folder for each scenario file.
#
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/ci/azchat_pictures.sh' --codegen --artifacts 'demo-out/azchat-shots/**
#   demo-out/azchat-logs/**
#   demo-out/azchat-tests.txt'
#
# CHAT_FILES="thread send" runs only the scenario files whose name holds one of the words; CHAT_ONLY="scenarios" runs only the named
# steps (build, tests, scenarios, srcgate). A file whose name holds `_phone_` runs with AZCHAT_FORM=phone in a window of 412 x 915.
# Steps do not stop each other; the last lines are one `STEP <name> <exit>` each, the exit code is 0 only when all passed.
set -uo pipefail
names=()
codes=()
only="${CHAT_ONLY:-}"
step() {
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
  return 0
}

# 1. the QA build of AzChat over the bindings: lib.desktop-e2e and AzChat-e2e-linux
step build bash scripts/ci/desktop_e2e_build.sh linux AzChat

# 2. the unit tests of the app (the files next to the sources), linked against the whole C ABI of this tree: the library of the QA
#    build holds only what the shipped app calls, and the test code calls more (as in scripts/ci/azworkspace_pictures.sh)
mkdir -p demo-out
tests() {
  cargo build -p azul-dll --features build-dll || return 1
  local cabi_dir
  cabi_dir="$(mktemp -d)"
  cp target/debug/libazul.so "$cabi_dir/" 2>/dev/null
  AZ_LINK_PATH="$cabi_dir" LD_LIBRARY_PATH="$cabi_dir" cargo test -p AzChat -p azul-chat-core --lib --no-fail-fast 2>&1 | tee demo-out/azchat-tests.txt
  return "${PIPESTATUS[0]}"
}
step tests tests

# 3. the scenarios, headless (AZ_BACKEND=headless), every take_screenshot copied to AZ_E2E_SHOT_DIR; one process for each file
scenarios() {
  local code=0 out=demo-out/azchat-shots logs=demo-out/azchat-logs file stem data size form
  mkdir -p "$out" "$logs"
  for file in examples/azul-chat/e2e/*.json; do
    [ -f "$file" ] || continue
    stem="$(basename "$file" .json)"
    if [ -n "${CHAT_FILES:-}" ]; then
      local hit=0 w
      for w in $CHAT_FILES; do case "$stem" in *"$w"*) hit=1 ;; esac; done
      [ "$hit" -eq 1 ] || continue
    fi
    mkdir -p "$out/$stem"
    data="$(mktemp -d)"
    size=1280x800
    form=""
    case "$stem" in *_phone_*) form=phone; size=412x915 ;; esac
    env ${form:+"AZCHAT_FORM=$form"} AZ_E2E="$PWD/$file" AZ_E2E_SHOT_DIR="$PWD/$out/$stem" AZ_BACKEND=headless AZ_LOG=off \
      AZLIN_DATA="$data" AZLIN_CONFIG=off \
      timeout 600 "demo-out/apps/AzChat-e2e-linux" --sample --data-dir "$data" --size "$size" --mode light --language en --theme flora \
      > "$logs/$stem.txt" 2>&1
    local c=$?
    echo "=== scenario $stem exit $c"
    grep -E "^test |^---- |test result|step [0-9]+: |FAIL" "$logs/$stem.txt" | head -40
    grep -o "SHOT .*" "$logs/$stem.txt" > "$logs/$stem.captions.txt" || true
    [ "$c" -eq 0 ] || code=1
  done
  return "$code"
}
step scenarios scenarios

# 4. the source gates (the strings, the global state, the crypto roles)
step srcgate cargo test -p azul-srcgate --no-fail-fast

echo
bad=0
for i in "${!names[@]}"; do
  echo "STEP ${names[$i]} ${codes[$i]}"
  [ "${codes[$i]}" -eq 0 ] || bad=1
done
ls -la demo-out/azchat-shots 2>/dev/null | head -50
exit "$bad"
