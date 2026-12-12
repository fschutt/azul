#!/usr/bin/env bash
# A first look at `AzCI job` on a CI runner: one small job natively, one in a guest. CI runners only.
#   bash libs/azci/analysis/job_smoke.sh <AzCI>
set -u
AZCI=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
FILE=.github/workflows/rust.yml
W="${RUNNER_TEMP:-$HOME}/azci-job-smoke"
mkdir -p "$W/nomaster" target/out/job-smoke
echo '{"format":1,"tools":[],"tables":{}}' > "$W/nomaster/index.json"
export AZCI_HOME="$W/home" AZLIN_CI_RUNS="$W/runs" AZCI_MASTER_URL="$W/nomaster"
for spec in "native:no_std_check:--native --unknown run" "guest:docs_lock:--keep-going --unknown run --step-limit 120"; do
  place=${spec%%:*}; rest=${spec#*:}; job=${rest%%:*}; flags=${rest#*:}
  start=$(date +%s.%N)
  # shellcheck disable=SC2086
  "$AZCI" job "$FILE" "$job" $flags --json-to "target/out/job-smoke/$place-$job.json" > "target/out/job-smoke/$place-$job.txt" 2>&1
  echo "SMOKE $place $job exit=$? wall=$(awk -v a="$start" -v b="$(date +%s.%N)" 'BEGIN { printf "%.1f", b - a }')"
  cut -c1-300 "target/out/job-smoke/$place-$job.txt" | head -n 60 | sed "s/^/SMOKE $place $job: /"
done
