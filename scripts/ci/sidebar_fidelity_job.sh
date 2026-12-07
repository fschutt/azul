#!/usr/bin/env bash
# sidebar_fidelity_job.sh: the pictures of the shared widgets on the current code, from the desktop QA build and the headless CPU renderer.
#
#   bash scripts/ci/sidebar_fidelity_job.sh
#
# 1. the desktop QA build of AzWidgets, AzDrive and AzWriter (scripts/ci/desktop_e2e_build.sh: libazul with the E2E scripting)
# 2. the scenario files of scripts/ci/sidebar_fidelity.py at scale 2 (SF_DPI="192 96" for both scales), pictures in sidebar-fidelity-out/
#
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/ci/sidebar_fidelity_job.sh' --codegen --artifacts 'sidebar-fidelity-out/**'
set -uo pipefail
if [ "${GITHUB_ACTIONS:-}" = "true" ]; then
  sudo apt-get update -qq || true
  sudo apt-get install -y -qq fonts-liberation fonts-dejavu-core fonts-noto-core || true
fi
if [ -z "${SF_APPS_DIR:-}" ]; then
  # the gate before this job may have taken the generated bindings with it (a clean of the target folder)
  if [ ! -f target/codegen/dll_api_internal.rs ]; then
    cargo run -r -p azul-doc codegen all 2>&1 | tail -5
  fi
  bash scripts/ci/desktop_e2e_build.sh linux AzWidgets AzDrive AzWriter AzSheets AzShow 2>&1 | tail -80
  echo "BUILD exit ${PIPESTATUS[0]}"
  SF_APPS_DIR=demo-out/apps
fi
dpis=()
for d in ${SF_DPI:-192}; do dpis+=(--dpi "$d"); done
python3 scripts/ci/sidebar_fidelity.py "$SF_APPS_DIR" sidebar-fidelity-out "${dpis[@]}"
code=$?
echo "PICTURES exit $code"
find sidebar-fidelity-out -name '*.png' | sort | wc -l
exit $code
