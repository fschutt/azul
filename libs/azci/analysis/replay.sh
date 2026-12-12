#!/usr/bin/env bash
# Replays real runs of rust.yml through the planner, on a runner. For each run in analysis/replay/<id>/:
# the workflow files of the commit of that run, the jobs that ran with their seconds, and three
# networks: ideal (no limit), limits (18 jobs at once, 5 on macOS), account (plus the jobs of other
# runs), queued (plus the median wait of the other runs) and waited (plus this run's own median wait). Prints one RESULT line per run and network; replay_table.py makes the table.
#   bash libs/azci/analysis/replay.sh [run id ...]
set -u
B=target/e2e-dll/azci
M=libs/azci/testdata/tools.json.sample
R=libs/azci/analysis/replay
if [ $# -gt 0 ]; then ids="$*"; else ids=$(ls "$R"); fi
for id in $ids; do
  sha=$(python3 -I -c "import json,sys; print(json.load(open(sys.argv[1]))['sha'])" "$R/$id/run.json")
  dir=target/replay/$id
  mkdir -p "$dir"
  if git fetch -q --depth=1 origin "$sha" 2>/dev/null && git archive "$sha" .github | tar -x -C "$dir"; then
    for variant in ideal limits account queued waited; do
      line=$($B plan "$dir/.github/workflows/rust.yml" --manifest $M --costs "$R/$id/costs.toml" \
        --network "fake:$R/$id/$variant.toml" --assume-runnable --summary 2>&1 | tail -1)
      echo "RESULT $id $variant $line"
    done
  else
    echo "RESULT $id none the commit $sha could not be fetched"
  fi
done
