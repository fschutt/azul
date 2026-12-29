#!/usr/bin/env bash
# azworkspace_pictures.sh: the QA of AzWorkspace in one job: the desktop QA build (the shipped library plus the debug server and the
# e2e executor, scripts/ci/desktop_e2e_build.sh), the unit tests of the app linked against that library, and every scenario file of
# apps/workspace/e2e (desktop and phone, fake data only) with its pictures: take_screenshot is a CPU render of the window at
# rest, numbered in capture order from 1, one folder for each scenario file.
#
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/ci/azworkspace_pictures.sh' --codegen --artifacts 'demo-out/azworkspace-shots/**
#   demo-out/e2e-azworkspace/**
#   demo-out/results/*.json
#   demo-out/azworkspace-tests.txt'
#
# Steps do not stop each other; the last lines are one `STEP <name> <exit>` each, the exit code is 0 only when all passed. The matrix
# exits 0 on a FAIL verdict, so the verdicts are read by a step of their own (scripts/ci/tabs_verdicts.py).
set -uo pipefail
names=()
codes=()
step() {
  local name="$1"
  shift
  echo "=== STEP $name: $*"
  "$@"
  local code=$?
  names+=("$name")
  codes+=("$code")
  echo "=== STEP $name: exit $code"
  return 0
}

# 1. the QA build of AzWorkspace over the bindings: lib.desktop-e2e and AzWorkspace-e2e-linux
step build bash scripts/ci/desktop_e2e_build.sh linux AzWorkspace

# 2. the unit tests of the app (the files next to the sources), linked against the whole C ABI of this tree: the library of the QA
#    build holds only what the shipped app calls, and the test code calls more (the widgets of the toolkit, as in
#    scripts/ci/mobile_apps_gate.sh)
mkdir -p demo-out
step dll cargo build -p azul-dll --features build-dll
cabi_dir="$(mktemp -d)"
cp target/debug/libazul.so "$cabi_dir/" 2>/dev/null
app_tests() {
  AZ_LINK_PATH="$cabi_dir" LD_LIBRARY_PATH="$cabi_dir" cargo test -p azlin-workspace --lib --no-fail-fast 2>&1 | tee demo-out/azworkspace-tests.txt
  return "${PIPESTATUS[0]}"
}
step tests app_tests

# 3. the scenarios, headless (AZ_BACKEND=headless is the matrix's own), every take_screenshot copied to AZ_E2E_SHOT_DIR
matrix="python3 scripts/ci/e2e_matrix.py desktop --repo . --bin AzWorkspace=demo-out/apps/AzWorkspace-e2e-linux"
mkdir -p demo-out/azworkspace-shots demo-out/e2e-azworkspace
for file in apps/workspace/e2e/*.json; do
  stem="$(basename "$file" .json)"
  mkdir -p "demo-out/azworkspace-shots/$stem"
  step "scenario_$stem" env AZ_E2E_SHOT_DIR="$PWD/demo-out/azworkspace-shots/$stem" $matrix --only "$stem" --out "demo-out/e2e-azworkspace/$stem"
done
step verdicts python3 scripts/ci/tabs_verdicts.py demo-out/e2e-azworkspace

# 4. the source gates (the transport class of the app's one network client, the strings, the global state)
step srcgate cargo test -p azlin-srcgate --no-fail-fast

echo
bad=0
for i in "${!names[@]}"; do
  echo "STEP ${names[$i]} ${codes[$i]}"
  [ "${codes[$i]}" -eq 0 ] || bad=1
done
ls -la demo-out/azworkspace-shots 2>/dev/null | head -50
exit "$bad"
