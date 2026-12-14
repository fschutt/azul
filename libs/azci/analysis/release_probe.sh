#!/usr/bin/env bash
# What a CI runner can say about the workflows of the repository and about the owner's devices. Nothing is run and no node is needed.
#   P  every workflow file of .github/workflows: `azci inventory` and `azci check --ready --plan` with the tool list of the repository
#      (libs/azci-tools/tools.json); the check judges a run as a push, so the inputs of a dispatch are empty. rust.yml also with --called.
#   F  the plan of the replay of run 48315972528 (36 jobs, measured wall 3680 s) on GitHub's runners as the model sees them, and on
#      the devices of the fleet note (networks/fleet-*.toml). All of F is model output, never a measurement.
#   bash libs/azci/analysis/release_probe.sh <azci> [probe|fleet|all]
# One PROBE line for each file and command (the exit code), one FLEET line for each network, mode and skip. CI runners only.
set -u
AZCI=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
PART=${2:-all}
W="${RUNNER_TEMP:-$PWD/target}/azci-release-probe"
OUT=target/out/probe
mkdir -p "$W/nomaster" "$OUT"
echo '{"format":1,"tools":[],"tables":{}}' > "$W/nomaster/index.json"
export AZCI_HOME="$W/home" AZLIN_CI_RUNS="$W/runs" AZCI_MASTER_URL="$W/nomaster"
TOOLS=libs/azci-tools/tools.json
SAMPLE=libs/azci/testdata/tools.json.sample
echo "PROBE machine $(uname -m) $(nproc) cpus"

if [ "$PART" = probe ] || [ "$PART" = all ]; then
  for file in .github/workflows/*.yml; do
    name=$(basename "$file" .yml)
    "$AZCI" inventory "$file" > "$OUT/$name.inventory.txt" 2>&1
    echo "PROBE $name inventory exit $?"
    "$AZCI" check "$file" --ready --plan --manifest "$TOOLS" > "$OUT/$name.check.txt" 2>&1
    echo "PROBE $name check exit $?"
    "$AZCI" check "$file" --ready --manifest "$TOOLS" --json > "$OUT/$name.check.json" 2>&1
    echo "PROBE $name check-json exit $?"
  done
  "$AZCI" check .github/workflows/rust.yml --ready --plan --called --manifest "$TOOLS" > "$OUT/rust-called.check.txt" 2>&1
  echo "PROBE rust called check exit $?"
  "$AZCI" check .github/workflows/rust.yml --ready --plan --manifest "$SAMPLE" > "$OUT/rust-sample.check.txt" 2>&1
  echo "PROBE rust sample-tools check exit $?"
  "$AZCI" check .github/workflows/rust.yml --wanted --manifest "$TOOLS" > "$OUT/rust.wanted.txt" 2>&1
  echo "PROBE rust wanted exit $?"
fi

if [ "$PART" = fleet ] || [ "$PART" = all ]; then
  R=libs/azci/analysis/replay
  id=48315972528
  sha=$(python3 -I -c "import json,sys; print(json.load(open(sys.argv[1]))['sha'])" "$R/$id/run.json")
  dir=target/replay/$id
  mkdir -p "$dir"
  if ! { [ -f "$dir/.github/workflows/rust.yml" ] || { git fetch -q --depth=1 origin "$sha" 2>/dev/null && git archive "$sha" .github | tar -x -C "$dir"; }; }; then
    echo "FLEET $id none the commit $sha could not be fetched"
    exit 1
  fi
  flow="$dir/.github/workflows/rust.yml"
  costs="$R/$id/costs.toml"
  flags_of() {
    case $1 in
      off) echo "" ;;
      lanes0) echo "--lanes builtin --cache-hit-share 0" ;;
      lanes) echo "--lanes builtin" ;;
    esac
  }
  # plan_modes <name> <network file>
  plan_modes() {
    local name=$1 file=$2 mode skip flags line
    for mode in off lanes0 lanes; do
      flags=$(flags_of $mode)
      for skip in all skip; do
        extra=""
        [ "$skip" = skip ] && extra="--skip-unrunnable"
        line=$("$AZCI" plan "$flow" --manifest "$SAMPLE" --costs "$costs" --network "fake:$file" --assume-runnable --summary $flags $extra 2>&1 | tail -1)
        echo "FLEET $id $name $mode $skip $line"
      done
      "$AZCI" plan "$flow" --manifest "$SAMPLE" --costs "$costs" --network "fake:$file" --assume-runnable --explain $flags > "$OUT/plan-$name-$mode.txt" 2>&1
      echo "FLEET $id $name $mode explain exit $?"
      "$AZCI" plan "$flow" --manifest "$SAMPLE" --costs "$costs" --network "fake:$file" --assume-runnable --json $flags > "$OUT/plan-$name-$mode.json" 2>&1
      echo "FLEET $id $name $mode json exit $?"
    done
  }
  plan_modes github "$R/$id/account.toml"
  for net in fleet-speed1000 fleet-geekbench fleet-nomac fleet-box-only; do
    plan_modes "$net" "libs/azci/analysis/networks/$net.toml"
  done
fi
