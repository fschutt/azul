#!/usr/bin/env bash
# azerp_pictures.sh: the scenario files of AzERP in one job, with their pictures: the desktop QA build (the shipped library plus the
# debug server and the e2e executor, scripts/ci/desktop_e2e_build.sh), then every file of examples/azul-erp/e2e (desktop and phone
# presets, fake data only) in that build, and the verdicts. take_screenshot is a CPU render of the window at rest, numbered in capture
# order from 1, one folder for each scenario file.
#
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/ci/azerp_pictures.sh' --codegen --artifacts 'demo-out/azerp-shots/**
#   demo-out/e2e-azerp/**
#   demo-out/results/*.json'
#
# AZERP_FILES names files (stems, space separated) to run only those. The day is fixed (AZERP_TODAY) so that the book values of the
# asset scenarios are the same on every run; a scene sets its own day.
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

# 1. the QA build of AzERP over the bindings: lib.desktop-e2e and AzERP-e2e-linux
step build bash scripts/ci/desktop_e2e_build.sh linux AzERP

# 2. the scenarios, headless (AZ_BACKEND=headless is the matrix's own), every take_screenshot copied to AZ_E2E_SHOT_DIR
export AZERP_TODAY=2026-10-03
matrix="python3 scripts/ci/e2e_matrix.py desktop --repo . --bin AzERP=demo-out/apps/AzERP-e2e-linux"
mkdir -p demo-out/azerp-shots demo-out/e2e-azerp
for file in examples/azul-erp/e2e/*.json; do
  stem="$(basename "$file" .json)"
  if [ -n "${AZERP_FILES:-}" ]; then
    case " $AZERP_FILES " in
      *" $stem "*) ;;
      *) continue ;;
    esac
  fi
  mkdir -p "demo-out/azerp-shots/$stem"
  step "scenario_$stem" env AZ_E2E_SHOT_DIR="$PWD/demo-out/azerp-shots/$stem" $matrix --only "$stem" --out "demo-out/e2e-azerp/$stem"
done
step verdicts python3 scripts/ci/tabs_verdicts.py demo-out/e2e-azerp

echo
bad=0
for i in "${!names[@]}"; do
  echo "STEP ${names[$i]} ${codes[$i]}"
  [ "${codes[$i]}" -eq 0 ] || bad=1
done
ls -la demo-out/azerp-shots 2>/dev/null | head -60
exit "$bad"
