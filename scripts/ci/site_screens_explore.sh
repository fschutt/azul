#!/usr/bin/env bash
# EXPLORATION ONLY, never lands: the job, then every existing scenario file of the three apps, to see the apps as they stand.
set -uo pipefail
bash scripts/ci/site_screens_job.sh
echo "JOB EXIT $?"
export AZ_LINK_PATH="$PWD/site-screens-work/link"
export LD_LIBRARY_PATH="$AZ_LINK_PATH${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
mkdir -p explore
for pair in AzWriter:azul-writer AzSheets:azul-sheets AzShow:azul-show; do
  app="${pair%%:*}"; folder="${pair##*:}"
  for file in examples/$folder/e2e/*.json; do
    case "$file" in *open_with*|*a11y*|*text_sizes*) continue;; esac
    stem="$(basename "$file" .json)"
    data="$(mktemp -d)"
    mkdir -p "explore/$stem"
    start=$SECONDS
    AZ_E2E="$PWD/$file" AZ_E2E_SHOT_DIR="$PWD/explore/$stem" AZ_BACKEND=headless AZ_LOG=off AZLIN_CONFIG=off \
      timeout 300 "target/debug/$app" --data-dir "$data" --sample > "explore/$stem.txt" 2>&1
    echo "explore $stem exit $? ($(find explore/$stem -name '*.png' | wc -l) pictures, $((SECONDS - start)) s)"
  done
done
