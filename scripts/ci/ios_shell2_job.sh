#!/usr/bin/env bash
# ios_shell2_job.sh: ONE macOS run for the iOS half of the Android and iOS shell rows E62b and WPF-3: the map of AzMaps on the Simulator
# (scripts/ci/ios_azmaps_job.sh), then the share and open-with proof with idb for the tap on the system's alert of a link
# (AZ_FILES_IDB=1 scripts/ci/ios_files_job.sh). Each part goes on whatever the other said; the verdicts are in the files.
#   scripts/remote.sh run <full sha> macos-15 'bash scripts/ci/ios_shell2_job.sh' --codegen --artifacts 'demo-out/qa-azmaps-ios/**
#   demo-out/ios-files/**
#   demo-out/ios-files/pictures/*
#   demo-out/results/*'
set -uxo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
cd "$here/../.."
t0=$(date +%s)
bash scripts/ci/ios_azmaps_job.sh
echo "AZMAPS PART EXIT: $? after $(( $(date +%s) - t0 )) s"
AZ_FILES_IDB=1 bash scripts/ci/ios_files_job.sh
echo "FILES PART EXIT: $? after $(( $(date +%s) - t0 )) s"
exit 0
