#!/usr/bin/env bash
# The plan with the hosted macOS jobs left out, swept over the speed ratio of the wasm lane, the number of own machines and the cache.
# MODEL OUTPUT, not a measurement. CI runners only (the workflow of the run is fetched from git).
#   bash libs/azci/analysis/nomac.sh [run id] [detail|floor]
# `floor` runs no sweep either: FLOOR lines for own 4 and 8 machines at cache 0.72, as they are, without the spans of other runs, with one own Windows
# machine, and both (floor_network.py).
# `detail` runs no sweep: it prints, for four cells of both workflows, which jobs were left out and why, and what ends the plan.
# How macOS is left out: FILTERED. The network has no macOS node (nomac_network.py), and `plan --skip-unrunnable` does not place a job that
# no node can take and does not hold back the jobs that wait for it. The jobs of other runs of the account stay as the busy spans of the pool.
# One NOMAC line for each cell: wall (makespan_s) and summed machine seconds (summed_s) of the placed jobs, and how many jobs were left out.
set -u
B=target/e2e-dll/azci
M=libs/azci/testdata/tools.json.sample
R=libs/azci/analysis/replay
T=target/nomac
mkdir -p "$T"
id=${1:-47498680679}
sha=$(python3 -I -c "import json,sys; print(json.load(open(sys.argv[1]))['sha'])" "$R/$id/run.json")
dir=target/replay/$id
mkdir -p "$dir"
{ [ -f "$dir/.github/workflows/rust.yml" ] || { git fetch -q --depth=1 origin "$sha" 2>/dev/null && git archive "$sha" .github | tar -x -C "$dir"; }; } || { echo "NOMAC none the commit $sha could not be fetched"; exit 1; }
python3 -I libs/azci/analysis/nomac_network.py "$R/$id/account.toml" "$T/account-nomac.toml"
for n in 1 2 4 8; do
  python3 -I libs/azci/analysis/whatif_network.py "$T/account-nomac.toml" $n "$T/own$n-nomac.toml" 8 1000 1000 lockdown
  python3 -I libs/azci/analysis/whatif_network.py "$R/$id/account.toml" $n "$T/own$n-mac.toml" 8 1000 1000 lockdown
done
detail() { # label workflow costs network flags...
  local label=$1 flow=$2 costs=$3 net=$4
  shift 4
  $B plan "$flow" --manifest $M --costs "$costs" --network "fake:$net" --assume-runnable "$@" > "$T/detail.txt" 2>&1
  echo "DETAIL $label"
  grep -A9 "cannot run on any node" "$T/detail.txt" | cut -c1-200
  sed -n '/what ends the plan/,/the chain has/p' "$T/detail.txt" | cut -c1-200
  # the jobs left out, each with its reason
  $B plan "$flow" --manifest $M --costs "$costs" --network "fake:$net" --assume-runnable --json "$@" > "$T/detail.json" 2> /dev/null
  python3 -I -c '
import json, sys
text = open(sys.argv[1]).read()
try:
    plan = json.loads(text[text.index("{"):])
except ValueError:
    print("LEFT the plan JSON could not be read")
    raise SystemExit
left = [j for j in plan["jobs"] if j.get("cannot_run")]
print("LEFT %d jobs" % len(left))
for j in left:
    print("LEFT %s | %s" % (j["name"][:62], j["cannot_run"][0][:120]))
' "$T/detail.json"
}
cell() { # label workflow costs network flags...
  local label=$1 flow=$2 costs=$3 net=$4
  shift 4
  local line
  line=$($B plan "$flow" --manifest $M --costs "$costs" --network "fake:$net" --assume-runnable --summary "$@" 2>&1 | tail -1)
  echo "${PREFIX:-NOMAC} $label $line"
}
for which in run master; do
  if [ $which = run ]; then
    flow=$dir/.github/workflows/rust.yml
    costs=$R/$id/costs.toml
    label=$id
  else
    flow=libs/azci/testdata/rust.yml.master
    costs=libs/azci/testdata/costs.rust.toml
    label=master
  fi
  if [ "${2:-}" = floor ]; then
    # what the floor is made of: own machines, ratio and cache as in the table, then without the spans of other runs, with one own Windows machine, both, and without the spans with three
    PREFIX=FLOOR
    for n in 4 8; do
      python3 -I libs/azci/analysis/floor_network.py "$T/own$n-nomac.toml" "$T/own$n-nobusy.toml" nobusy
      python3 -I libs/azci/analysis/floor_network.py "$T/own$n-nomac.toml" "$T/own$n-win.toml" win1
      python3 -I libs/azci/analysis/floor_network.py "$T/own$n-nomac.toml" "$T/own$n-nobusy-win.toml" nobusy win1
      python3 -I libs/azci/analysis/floor_network.py "$T/own$n-nomac.toml" "$T/own$n-nobusy-win3.toml" nobusy win3
      for variant in nomac nobusy win nobusy-win nobusy-win3; do
        for ratio in 3.4 2.0 1.0; do
          cell "$label own$n-$variant ratio=$ratio cache=0.72" "$flow" "$costs" "$T/own$n-$variant.toml" --skip-unrunnable --lanes builtin --wasm-speed-ratio $ratio --cache-hit-share 0.72
        done
      done
    done
    continue
  fi
  if [ "${2:-}" = detail ]; then
    detail "$label hosted-nomac" "$flow" "$costs" "$T/account-nomac.toml" --skip-unrunnable
    detail "$label own4-nomac ratio=3.4 cache=0" "$flow" "$costs" "$T/own4-nomac.toml" --skip-unrunnable --lanes builtin --wasm-speed-ratio 3.4 --cache-hit-share 0
    detail "$label own4-nomac ratio=2.0 cache=0.72" "$flow" "$costs" "$T/own4-nomac.toml" --skip-unrunnable --lanes builtin --wasm-speed-ratio 2.0 --cache-hit-share 0.72
    detail "$label own8-nomac ratio=1.0 cache=0.72" "$flow" "$costs" "$T/own8-nomac.toml" --skip-unrunnable --lanes builtin --wasm-speed-ratio 1.0 --cache-hit-share 0.72
    continue
  fi
  # the hosted account without macOS, and with it, as the reference of the model (no lane model: every node takes the measured seconds)
  cell "$label hosted-nomac off" "$flow" "$costs" "$T/account-nomac.toml" --skip-unrunnable
  cell "$label hosted-mac off" "$flow" "$costs" "$R/$id/account.toml"
  for n in 1 2 4 8; do
    for ratio in 3.4 2.5 2.0 1.5 1.0; do
      for share in 0 0.72; do
        cell "$label own$n-nomac ratio=$ratio cache=$share" "$flow" "$costs" "$T/own$n-nomac.toml" --skip-unrunnable --lanes builtin --wasm-speed-ratio $ratio --cache-hit-share $share
      done
    done
    # the same with macOS in (hosted, 5 slots), at the ratio of the model, to show what the filter changes
    for share in 0 0.72; do
      cell "$label own$n-mac ratio=3.4 cache=$share" "$flow" "$costs" "$T/own$n-mac.toml" --lanes builtin --wasm-speed-ratio 3.4 --cache-hit-share $share
    done
  done
done
