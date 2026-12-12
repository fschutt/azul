#!/usr/bin/env bash
# What the plan says about the two lanes and the cache, on a runner. For each run in analysis/replay/<id>/ and each network:
#   github   the account variant: hosted runners, which run every step as it is (their lane is native)
#   own N    N machines of 8 cores and 32 GB with the lockdown (wasm lane, native lane possible) instead of the hosted Linux runners
# each in these modes (the lane model is analysis/lanes.toml; its cache hit share is the default of `lanes`):
#   off      no lane model: every node takes the seconds the run measured
#   lanes0   --lanes builtin --cache-hit-share 0: both lanes, the cache off
#   lanes    --lanes builtin: both lanes, the cache with the measured hit share
#   hit55    --lanes builtin --cache-hit-share 0.55 (the commits that change the engine crates)
#   hit82    --lanes builtin --cache-hit-share 0.82 (the median pair of commits, the largest share the cache can take)
#   no-nl    --lanes builtin --no-native-lane: a job with a crate over the cap cannot run
#   r1 r1.5 r2   --lanes builtin with the speed ratio 1, 1.5 and 2 instead of 3.4 (the cache with the measured share)
#   r1.5-0 r2-0  the same with the cache off
#   fair fair55 fair82   --cache-both: the hosted runners take the same hit share as the own machines (both sides cached alike);
#            the hosted figure of a real run has no cache effect, its caches hit in 1 of 195 steps (PLAN_ANALYSIS section 10)
# and the workflow of master (testdata/rust.yml.master with the cost model testdata/costs.rust.toml) on the account of the first run.
#   bash libs/azci/analysis/lanes.sh [run id ...]
# One LANES line for each.
set -u
B=target/e2e-dll/azci
M=libs/azci/testdata/tools.json.sample
R=libs/azci/analysis/replay
T=target/lanes
mkdir -p "$T"
MODES="off lanes0 lanes hit55 hit82 no-nl r1 r1.5 r2 r1.5-0 r2-0 fair fair55 fair82"
flags_of() {
  case $1 in
    off) echo "" ;;
    lanes0) echo "--lanes builtin --cache-hit-share 0" ;;
    lanes) echo "--lanes builtin" ;;
    hit55) echo "--lanes builtin --cache-hit-share 0.55" ;;
    hit82) echo "--lanes builtin --cache-hit-share 0.82" ;;
    no-nl) echo "--lanes builtin --no-native-lane" ;;
    r1) echo "--lanes builtin --wasm-speed-ratio 1" ;;
    r1.5) echo "--lanes builtin --wasm-speed-ratio 1.5" ;;
    r2) echo "--lanes builtin --wasm-speed-ratio 2" ;;
    r1.5-0) echo "--lanes builtin --wasm-speed-ratio 1.5 --cache-hit-share 0" ;;
    r2-0) echo "--lanes builtin --wasm-speed-ratio 2 --cache-hit-share 0" ;;
    fair) echo "--lanes builtin --cache-both" ;;
    fair55) echo "--lanes builtin --cache-both --cache-hit-share 0.55" ;;
    fair82) echo "--lanes builtin --cache-both --cache-hit-share 0.82" ;;
  esac
}
# plan <label> <workflow> <costs> <network name> <network file>
plan_modes() {
  local label=$1 flow=$2 costs=$3 name=$4 file=$5 modes=${6:-$MODES} mode flags line
  for mode in $modes; do
    flags=$(flags_of $mode)
    line=$($B plan "$flow" --manifest $M --costs "$costs" --network "fake:$file" --assume-runnable --summary $flags 2>&1 | tail -1)
    echo "LANES $label $name $mode $line"
  done
}
if [ $# -gt 0 ]; then ids="$*"; else ids="48315972528 47498680679"; fi
for id in $ids; do
  sha=$(python3 -I -c "import json,sys; print(json.load(open(sys.argv[1]))['sha'])" "$R/$id/run.json")
  dir=target/replay/$id
  mkdir -p "$dir"
  if ! { [ -f "$dir/.github/workflows/rust.yml" ] || { git fetch -q --depth=1 origin "$sha" 2>/dev/null && git archive "$sha" .github | tar -x -C "$dir"; }; }; then
    echo "LANES $id none the commit $sha could not be fetched"
    continue
  fi
  plan_modes "$id" "$dir/.github/workflows/rust.yml" "$R/$id/costs.toml" github "$R/$id/account.toml"
  for n in 1 2 4 8; do
    python3 -I libs/azci/analysis/whatif_network.py "$R/$id/account.toml" $n "$T/$id-own$n.toml" 8 1000 1000 lockdown
    plan_modes "$id" "$dir/.github/workflows/rust.yml" "$R/$id/costs.toml" own$n "$T/$id-own$n.toml"
  done
  $B plan "$dir/.github/workflows/rust.yml" --manifest $M --costs "$R/$id/costs.toml" \
    --network "fake:$T/$id-own4.toml" --assume-runnable --lanes builtin 2>&1 | grep -E "^lanes:" | sed "s/^/LANESTEXT $id /"
  # own macOS machines as well: the hosted macOS runners (5 for the account) are what ends the plan
  for n in 4 8; do
    for m in 1 2; do
      python3 -I libs/azci/analysis/whatif_network.py "$R/$id/account.toml" $n "$T/$id-own${n}m$m.toml" 8 1000 1000 lockdown mac$m
      plan_modes "$id" "$dir/.github/workflows/rust.yml" "$R/$id/costs.toml" own${n}m$m "$T/$id-own${n}m$m.toml" "lanes fair"
    done
  done
  for n in 4 8; do
    for mode in lanes fair; do
      $B plan "$dir/.github/workflows/rust.yml" --manifest $M --costs "$R/$id/costs.toml" --network "fake:$T/$id-own$n.toml" \
        --assume-runnable $(flags_of $mode) 2>&1 | sed -n '/^what ends the plan/,/^the chain has/p' | sed "s/^/FLOOR $id own$n $mode /"
    done
  done
done
# the workflow of master, with the median cost of a job where the model has none
id=47498680679
for n in 1 2 4 8; do
  python3 -I libs/azci/analysis/whatif_network.py "$R/$id/account.toml" $n "$T/$id-own$n.toml" 8 1000 1000 lockdown
done
plan_modes master libs/azci/testdata/rust.yml.master libs/azci/testdata/costs.rust.toml github "$R/$id/account.toml"
for n in 1 2 4 8; do
  plan_modes master libs/azci/testdata/rust.yml.master libs/azci/testdata/costs.rust.toml own$n "$T/$id-own$n.toml"
done
$B plan libs/azci/testdata/rust.yml.master --manifest $M --costs libs/azci/testdata/costs.rust.toml \
  --network "fake:$T/$id-own4.toml" --assume-runnable --lanes builtin 2>&1 | grep -E "^lanes:" | sed "s/^/LANESTEXT master /"
for n in 4 8; do
  for mode in lanes fair; do
    $B plan libs/azci/testdata/rust.yml.master --manifest $M --costs libs/azci/testdata/costs.rust.toml --network "fake:$T/$id-own$n.toml" \
      --assume-runnable $(flags_of $mode) 2>&1 | sed -n '/^what ends the plan/,/^the chain has/p' | sed "s/^/FLOOR master own$n $mode /"
  done
done
for n in 4 8; do
  for m in 1 2; do
    python3 -I libs/azci/analysis/whatif_network.py "$R/$id/account.toml" $n "$T/$id-own${n}m$m.toml" 8 1000 1000 lockdown mac$m
    plan_modes master libs/azci/testdata/rust.yml.master libs/azci/testdata/costs.rust.toml own${n}m$m "$T/$id-own${n}m$m.toml" "lanes fair"
  done
done
