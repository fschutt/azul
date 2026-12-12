#!/usr/bin/env bash
# The calibration of the plan against the real runs, with the knobs of the model: the order in which jobs that are ready at the
# same time start (the longest chain first, or the order of the workflow as a queue of hosted runners does it), the number of
# jobs of the account at once (G) and the number of them on macOS (M). On a runner, after building AzCI:
#   bash libs/azci/analysis/calibrate.sh > cal.log; python3 -I libs/azci/analysis/calibrate_table.py libs/azci/analysis/replay cal.log
# One CAL line for each run, order, G and M: the makespan of the plan in seconds.
# AZCI_BIN, AZCI_REPLAY and AZCI_CALIBRATE name another program, another folder of replays and another work folder: with two
# trees of the repository built next to each other, the two logs can be compared line by line.
set -u
B=${AZCI_BIN:-target/e2e-dll/azci}
M=libs/azci/testdata/tools.json.sample
R=${AZCI_REPLAY:-libs/azci/analysis/replay}
T=${AZCI_CALIBRATE:-target/calibrate}
mkdir -p "$T"
for id in $(ls "$R"); do
  [ -f "$R/$id/run.json" ] || continue
  sha=$(python3 -I -c "import json,sys; print(json.load(open(sys.argv[1]))['sha'])" "$R/$id/run.json")
  dir=target/replay/$id
  mkdir -p "$dir"
  if ! { [ -f "$dir/.github/workflows/rust.yml" ] || { git fetch -q --depth=1 origin "$sha" 2>/dev/null && git archive "$sha" .github | tar -x -C "$dir"; }; }; then
    echo "CAL $id none the commit $sha could not be fetched"
    continue
  fi
  for order in rank fifo; do
    flags=""
    [ "$order" = fifo ] && flags="--model fifo"
    for g in 12 14 16 18 20; do
      for m in 1 2 3 4 5; do
        sed -e "/^\[pool.gh\]/,/^$/ s/^slots = .*/slots = $g/" -e "/^\[pool.gh-mac\]/,/^$/ s/^slots = .*/slots = $m/" "$R/$id/account.toml" > "$T/$id-$g-$m.toml"
        line=$($B plan "$dir/.github/workflows/rust.yml" --manifest $M --costs "$R/$id/costs.toml" \
          --network "fake:$T/$id-$g-$m.toml" --assume-runnable --summary $flags 2>&1 | tail -1)
        span=$(echo "$line" | sed -n 's/.*makespan_s=\([0-9]*\).*/\1/p')
        echo "CAL $id $order $g $m $span"
      done
    done
  done
done
